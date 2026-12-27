//! Engine side of the channels between two plugins' backends (plan API-35).
//!
//! `lithe_plugin_channels` decides and keeps the state; this module answers a
//! backend's `lithe/host/channels/*` requests with it and carries out the
//! actions it returns. Every write uses the lanes of `relay_hub`, so a backend
//! that stops reading its stdin stalls only what is sent to it, and the
//! messages to one backend keep the order in which the actions came.

use super::relay_hub::{find_session, string_param, HubWork, LaneWork, Lanes, SessionMap};
use super::{json_rpc_notification, LspLifecycleState, RelayHub, RuntimeSession};
use lithe_plugin_channels::{ChannelAction, ChannelFailure, ChannelTable, Delivery, OpenRequest};
use lithe_plugin_function_relay::RelayFailure;
use lithe_plugin_rpc::{
    codes, CHANNELS_CLOSE, CHANNELS_DID_CHANGE_PEERS, CHANNELS_OPEN, CHANNELS_PEERS, CHANNELS_SEND,
    HOST_SERVICE_CHANNELS,
};
use lithe_protocol::{CoreError, ErrorCode};
use serde_json::{json, Value};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Instant;

/// Channel work one session's lane performs.
pub(super) enum ChannelWork {
    /// Write a channel notification to the session.
    Notify { method: &'static str, params: Value },
    /// Write text to the session, then answer the end that sent it.
    Deliver(Delivery),
}

impl ChannelWork {
    /// Drops work whose session is gone. A notification has nobody left to
    /// read it, but the sender of a delivery waits for its answer.
    pub(super) fn abandon(self, hub: &RelayHub) {
        if let Self::Deliver(delivery) = self {
            hub.delivered(delivery, false);
        }
    }

    /// Performs the work on the session's own lane.
    pub(super) fn perform(self, hub: &RelayHub, session: &RuntimeSession) {
        match self {
            Self::Notify { method, params } => {
                // log-exempt: A write failure is already recorded by send_messages_or_fail, which also fails the session and so ends its channels.
                let _ = session.channel_notify(method, params);
            }
            Self::Deliver(delivery) => {
                let (method, params) = delivery.notification();
                let written = session.channel_notify(method, params).is_ok();
                hub.delivered(delivery, written);
            }
        }
    }
}

impl RelayHub {
    /// Answers a `lithe/host/channels/*` request of a plugin's backend.
    /// `Ok(None)` means the answer comes later, from a lane.
    pub(super) fn answer_channel_request(
        &self,
        session: &RuntimeSession,
        plugin_id: &str,
        method: &str,
        rpc_id: &Value,
        params: &Value,
    ) -> Result<Option<Value>, RelayFailure> {
        let actions = match method {
            CHANNELS_PEERS => {
                let point = string_param(params, "point")?;
                let peers = self.channels().peers(plugin_id, point);
                return peers.map(Some).map_err(relay_failure);
            }
            CHANNELS_OPEN => {
                let request = OpenRequest {
                    session_id: session.id.clone(),
                    plugin_id: plugin_id.to_string(),
                    rpc_id: rpc_id.clone(),
                    peer_plugin: string_param(params, "pluginID")?.to_string(),
                    point: string_param(params, "point")?.to_string(),
                };
                self.channels().open(request, Instant::now())
            }
            CHANNELS_SEND => {
                let channel_id = string_param(params, "channelID")?;
                let text = string_param(params, "text")?;
                self.channels()
                    .send(&session.id, rpc_id.clone(), channel_id, text)
            }
            CHANNELS_CLOSE => {
                let channel_id = string_param(params, "channelID")?;
                self.channels()
                    .close(&session.id, rpc_id.clone(), channel_id)
            }
            _ => Err(ChannelFailure {
                code: codes::HOST_UNAVAILABLE,
                message: "The host does not offer this method.",
            }),
        };
        self.send_channel(actions.map_err(relay_failure)?);
        Ok(None)
    }

    /// The channel table. Its lock is a leaf like the relay's: sessions take
    /// it while they hold their own locks, never the other way round.
    pub(super) fn channels(&self) -> MutexGuard<'_, ChannelTable> {
        self.channels.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn send_channel(&self, actions: Vec<ChannelAction>) {
        self.queue(actions.into_iter().map(HubWork::Channel));
    }

    fn delivered(&self, delivery: Delivery, written: bool) {
        let actions = self.channels().delivered(delivery, written);
        self.send_channel(actions);
    }

    /// Carries out one action on the main worker, which only plans: the writes
    /// happen on the lanes.
    pub(super) fn perform_channel(
        &self,
        sessions: &SessionMap,
        lanes: &mut Lanes,
        action: ChannelAction,
    ) {
        match action {
            ChannelAction::Reply {
                session_id,
                rpc_id,
                outcome,
            } => {
                let outcome = outcome.map_err(relay_failure);
                lanes.post(sessions, &session_id, LaneWork::Reply { rpc_id, outcome });
            }
            ChannelAction::Notify {
                session_id,
                method,
                params,
            } => {
                let work = ChannelWork::Notify { method, params };
                lanes.post(sessions, &session_id, LaneWork::Channel(work));
            }
            ChannelAction::Deliver(delivery) => {
                let receiver = delivery.receiver.clone();
                let work = ChannelWork::Deliver(delivery);
                lanes.post(sessions, &receiver, LaneWork::Channel(work));
            }
            ChannelAction::Connect { channel_id } => self.connect(sessions, &channel_id),
            ChannelAction::ReportOpen { session_id } => {
                let open = self.channels().open_channels(&session_id);
                if let Some(session) = find_session(sessions, &session_id) {
                    session.announce_open_channels(open);
                }
            }
            ChannelAction::PeersChanged { plugin_id, point } => {
                for session in channel_backends(sessions, &plugin_id) {
                    let work = ChannelWork::Notify {
                        method: CHANNELS_DID_CHANGE_PEERS,
                        params: json!({ "point": point }),
                    };
                    lanes.post(sessions, &session.id, LaneWork::Channel(work));
                }
            }
        }
    }

    /// Hands an opening channel to a ready backend of the other plugin, or
    /// asks the host, once, to start one.
    fn connect(&self, sessions: &SessionMap, channel_id: &str) {
        let Some(peer_plugin) = self.channels().opening(channel_id) else {
            return;
        };
        if self.connect_to_ready(sessions, channel_id, &peer_plugin) {
            return;
        }
        let notice = self.channels().wait_for_peer(channel_id);
        if let Some(notice) = notice {
            if let Some(session) = find_session(sessions, &notice.session_id) {
                session.announce_provider_start_required(&notice.peer_plugin);
            }
        }
        // A backend may have become ready between the search and the wait, and
        // its announcement found no waiting channel. Look once more.
        self.connect_to_ready(sessions, channel_id, &peer_plugin);
    }

    fn connect_to_ready(&self, sessions: &SessionMap, channel_id: &str, peer_plugin: &str) -> bool {
        let Some(peer) = channel_backends(sessions, peer_plugin).into_iter().next() else {
            return false;
        };
        let mut actions = self.channels().connect(channel_id, &peer.id);
        // The peer may have ended after it was found and before the table knew
        // it holds the channel, so nothing else would end the channel.
        if !peer.takes_channels() {
            actions.extend(self.channels().session_ended(&peer.id));
        }
        self.send_channel(actions);
        true
    }
}

/// The ready backends of `plugin_id` that hold the channel service.
fn channel_backends(sessions: &SessionMap, plugin_id: &str) -> Vec<Arc<RuntimeSession>> {
    let owned: Vec<Arc<RuntimeSession>> = {
        let sessions = sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions
            .values()
            .filter(|session| session.plugin_id.as_deref() == Some(plugin_id))
            .cloned()
            .collect()
    };
    owned
        .into_iter()
        .filter(|session| session.takes_channels())
        .collect()
}

fn relay_failure(failure: ChannelFailure) -> RelayFailure {
    RelayFailure::new(failure.code, failure.message)
}

impl RuntimeSession {
    /// Whether channels to this session's plugin can end here now.
    fn takes_channels(&self) -> bool {
        let Ok(state) = self.lock_state() else {
            return false;
        };
        self.function_relay_enabled
            && state.lifecycle == LspLifecycleState::Ready
            && state.client.initialized
            && state.client.plugin_function_version.is_some()
            && state.client.host_services.contains(HOST_SERVICE_CHANNELS)
    }

    /// Writes one channel notification to the backend. The write is bounded
    /// like a relayed call's.
    fn channel_notify(&self, method: &str, params: Value) -> Result<(), CoreError> {
        self.bounded_relay_write(|| {
            let outbound_order = self.lock_outbound_order()?;
            if self.lock_state()?.lifecycle != LspLifecycleState::Ready {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "The plugin's backend is not ready.",
                ));
            }
            let message = json_rpc_notification(method, params)?;
            self.send_messages_or_fail(&outbound_order, vec![message], "channel")
        })
    }
}
