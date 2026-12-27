//! The channels that are opening or open, and the declarations they rest on.

use crate::{
    connection, peers, ChannelAction, ChannelFailure, Declarations, MAX_CHANNELS_PER_BACKEND,
    MAX_PENDING_BYTES, MAX_PENDING_MESSAGES, NOT_OPEN, PEER_START_TIMEOUT,
};
use lithe_plugin_rpc::{codes, CHANNELS_DID_CLOSE, CHANNELS_DID_OPEN, CHANNELS_DID_RECEIVE};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Instant;

const TOO_MANY_CHANNELS: ChannelFailure = ChannelFailure::new(
    codes::HOST_LIMIT_EXCEEDED,
    "One of the two plugins has too many channels open.",
);

/// One request of a backend to open a channel.
pub struct OpenRequest {
    /// Session of the backend that asks.
    pub session_id: String,
    /// The plugin it belongs to.
    pub plugin_id: String,
    /// JSON-RPC ID of the request, echoed in the answer.
    pub rpc_id: Value,
    /// The plugin to connect to.
    pub peer_plugin: String,
    /// The extension point that connects the two.
    pub point: String,
}

/// Text on its way to the other end of a channel.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    /// Session that receives the text.
    pub receiver: String,
    channel_id: String,
    sender: String,
    rpc_id: Value,
    text: String,
}

impl Delivery {
    /// The method and params of the notification that carries the text.
    pub fn notification(&self) -> (&'static str, Value) {
        let params = json!({ "channelID": self.channel_id, "text": self.text });
        (CHANNELS_DID_RECEIVE, params)
    }
}

/// Tells the opener's session that the other plugin's backend must start.
pub struct StartNotice {
    /// Session that announces it to the host.
    pub session_id: String,
    /// Plugin whose backend must start.
    pub peer_plugin: String,
}

/// One end of a channel that is open.
struct End {
    session_id: String,
    /// What this end sent and the other has not taken yet.
    pending_bytes: usize,
    pending_messages: usize,
}

impl End {
    fn new(session_id: String) -> Self {
        Self {
            session_id,
            pending_bytes: 0,
            pending_messages: 0,
        }
    }

    fn may_send(&self, bytes: usize) -> bool {
        self.pending_messages == 0
            || (self.pending_messages < MAX_PENDING_MESSAGES
                && self.pending_bytes + bytes <= MAX_PENDING_BYTES)
    }
}

enum Phase {
    /// The other plugin's backend is being looked for.
    Opening {
        rpc_id: Value,
        give_up_at: Instant,
        /// Set once the host was asked to start the backend.
        waiting: bool,
    },
    /// Both backends have the channel; the second end is the peer's.
    Open { peer: End },
}

struct Channel {
    point: String,
    version: u32,
    opener_plugin: String,
    peer_plugin: String,
    opener: End,
    phase: Phase,
}

impl Channel {
    /// The end `session_id` holds of an open channel, and the other end's
    /// session.
    fn end_of(&mut self, session_id: &str) -> Option<(&mut End, &str)> {
        let Phase::Open { peer } = &mut self.phase else {
            return None;
        };
        if self.opener.session_id == session_id {
            Some((&mut self.opener, &peer.session_id))
        } else if peer.session_id == session_id {
            Some((peer, &self.opener.session_id))
        } else {
            None
        }
    }

    fn sessions(&self) -> impl Iterator<Item = &str> {
        let peer = match &self.phase {
            Phase::Opening { .. } => None,
            Phase::Open { peer } => Some(peer.session_id.as_str()),
        };
        std::iter::once(self.opener.session_id.as_str()).chain(peer)
    }
}

/// See the crate documentation.
#[derive(Default)]
pub struct ChannelTable {
    declarations: Declarations,
    channels: BTreeMap<String, Channel>,
    next_channel: u64,
}

impl ChannelTable {
    /// Replaces the enabled plugins. Channels their declarations no longer
    /// connect end, and plugins whose peers changed are told.
    pub fn configure(&mut self, declarations: Declarations) -> Vec<ChannelAction> {
        let previous = std::mem::replace(&mut self.declarations, declarations);
        let ended: Vec<String> = self
            .channels
            .iter()
            .filter(|(_, channel)| {
                let connected = connection(
                    &self.declarations,
                    &channel.opener_plugin,
                    &channel.point,
                    &channel.peer_plugin,
                );
                connected != Ok(channel.version)
            })
            .map(|(id, _)| id.clone())
            .collect();
        let mut actions = Vec::new();
        for channel_id in ended {
            let reason = ChannelFailure::new(
                codes::CHANNEL_PEER_DISABLED,
                "One of the two plugins was disabled or changed the extension point.",
            );
            actions.extend(self.end(&channel_id, reason));
        }
        actions.extend(self.changed_peers(&previous));
        actions
    }

    /// Whom to tell that its peers changed. A plugin that was not enabled
    /// before has nothing to update: it lists its peers when it starts.
    fn changed_peers(&self, previous: &Declarations) -> Vec<ChannelAction> {
        let mut actions = Vec::new();
        for (plugin_id, section) in &self.declarations {
            if !previous.contains_key(plugin_id) {
                continue;
            }
            for point in section.point_ids() {
                if peers(previous, plugin_id, point) != peers(&self.declarations, plugin_id, point)
                {
                    actions.push(ChannelAction::PeersChanged {
                        plugin_id: plugin_id.clone(),
                        point: point.to_string(),
                    });
                }
            }
        }
        actions
    }

    /// Answers `lithe/host/channels/peers`.
    pub fn peers(&self, plugin_id: &str, point: &str) -> Result<Value, ChannelFailure> {
        Ok(json!({ "peers": peers(&self.declarations, plugin_id, point)? }))
    }

    /// Records a channel that is opening. The opener is answered once the
    /// other plugin's backend has it, or with the reason it does not.
    pub fn open(
        &mut self,
        request: OpenRequest,
        now: Instant,
    ) -> Result<Vec<ChannelAction>, ChannelFailure> {
        let version = connection(
            &self.declarations,
            &request.plugin_id,
            &request.point,
            &request.peer_plugin,
        )?;
        if self.count_of(&request.session_id) >= MAX_CHANNELS_PER_BACKEND {
            return Err(TOO_MANY_CHANNELS);
        }
        self.next_channel += 1;
        let channel_id = format!("channel-{}", self.next_channel);
        self.channels.insert(
            channel_id.clone(),
            Channel {
                point: request.point,
                version,
                opener_plugin: request.plugin_id,
                peer_plugin: request.peer_plugin,
                opener: End::new(request.session_id),
                phase: Phase::Opening {
                    rpc_id: request.rpc_id,
                    give_up_at: now + PEER_START_TIMEOUT,
                    waiting: false,
                },
            },
        );
        Ok(vec![ChannelAction::Connect { channel_id }])
    }

    /// The plugin whose backend an opening channel needs; `None` once the
    /// channel is open or gone.
    pub fn opening(&self, channel_id: &str) -> Option<String> {
        let channel = self.channels.get(channel_id)?;
        matches!(channel.phase, Phase::Opening { .. }).then(|| channel.peer_plugin.clone())
    }

    /// Records that the other plugin has no ready backend. Returns the notice
    /// for the host to start one, only the first time the channel waits.
    pub fn wait_for_peer(&mut self, channel_id: &str) -> Option<StartNotice> {
        let channel = self.channels.get_mut(channel_id)?;
        let Phase::Opening { waiting, .. } = &mut channel.phase else {
            return None;
        };
        if std::mem::replace(waiting, true) {
            return None;
        }
        Some(StartNotice {
            session_id: channel.opener.session_id.clone(),
            peer_plugin: channel.peer_plugin.clone(),
        })
    }

    /// The other plugin's backend takes the channel. The opener is answered
    /// first, so nothing the peer sends can reach it before the answer.
    pub fn connect(&mut self, channel_id: &str, peer_session: &str) -> Vec<ChannelAction> {
        if self.opening(channel_id).is_none() {
            return Vec::new();
        }
        if self.count_of(peer_session) >= MAX_CHANNELS_PER_BACKEND {
            return self.end(channel_id, TOO_MANY_CHANNELS);
        }
        let Some(channel) = self.channels.get_mut(channel_id) else {
            return Vec::new();
        };
        let opened = Phase::Open {
            peer: End::new(peer_session.to_string()),
        };
        let Phase::Opening { rpc_id, .. } = std::mem::replace(&mut channel.phase, opened) else {
            return Vec::new();
        };
        vec![
            ChannelAction::Reply {
                session_id: channel.opener.session_id.clone(),
                rpc_id,
                outcome: Ok(json!({ "channelID": channel_id, "version": channel.version })),
            },
            ChannelAction::Notify {
                session_id: peer_session.to_string(),
                method: CHANNELS_DID_OPEN,
                params: json!({
                    "channelID": channel_id,
                    "pluginID": channel.opener_plugin,
                    "point": channel.point,
                    "version": channel.version,
                }),
            },
            ChannelAction::ReportOpen {
                session_id: channel.opener.session_id.clone(),
            },
            ChannelAction::ReportOpen {
                session_id: peer_session.to_string(),
            },
        ]
    }

    /// How many open channels end at a session.
    pub fn open_channels(&self, session_id: &str) -> usize {
        self.channels
            .values()
            .filter(|channel| matches!(channel.phase, Phase::Open { .. }))
            .filter(|channel| channel.sessions().any(|held| held == session_id))
            .count()
    }

    /// Takes text for the other end. The request is answered when that end's
    /// input took it, which is how a sender learns to slow down.
    pub fn send(
        &mut self,
        session_id: &str,
        rpc_id: Value,
        channel_id: &str,
        text: &str,
    ) -> Result<Vec<ChannelAction>, ChannelFailure> {
        let channel = self.channels.get_mut(channel_id).ok_or(NOT_OPEN)?;
        let (sender, receiver) = channel.end_of(session_id).ok_or(NOT_OPEN)?;
        if !sender.may_send(text.len()) {
            return Err(ChannelFailure::new(
                codes::HOST_LIMIT_EXCEEDED,
                "The other end has not taken the earlier messages yet.",
            ));
        }
        sender.pending_bytes += text.len();
        sender.pending_messages += 1;
        Ok(vec![ChannelAction::Deliver(Delivery {
            receiver: receiver.to_string(),
            channel_id: channel_id.to_string(),
            sender: session_id.to_string(),
            rpc_id,
            text: text.to_string(),
        })])
    }

    /// Answers the sender of a delivery. One that could not be written means
    /// the receiving process is unusable, so the channel ends.
    pub fn delivered(&mut self, delivery: Delivery, written: bool) -> Vec<ChannelAction> {
        let Delivery {
            receiver,
            channel_id,
            sender,
            rpc_id,
            text,
        } = delivery;
        let end = self
            .channels
            .get_mut(&channel_id)
            .and_then(|channel| channel.end_of(&sender));
        if let Some((end, _)) = end {
            end.pending_bytes -= text.len();
            end.pending_messages -= 1;
        }
        let mut actions = vec![ChannelAction::Reply {
            session_id: sender,
            rpc_id,
            outcome: if written {
                Ok(Value::Null)
            } else {
                Err(NOT_OPEN)
            },
        }];
        if !written {
            actions.extend(self.end_lost(&channel_id, &receiver));
        }
        actions
    }

    /// Answers `lithe/host/channels/close`. Both ends receive `didClose`,
    /// behind the text already on its way to them.
    pub fn close(
        &mut self,
        session_id: &str,
        rpc_id: Value,
        channel_id: &str,
    ) -> Result<Vec<ChannelAction>, ChannelFailure> {
        self.channels
            .get_mut(channel_id)
            .and_then(|channel| channel.end_of(session_id))
            .ok_or(NOT_OPEN)?;
        let mut actions = vec![ChannelAction::Reply {
            session_id: session_id.to_string(),
            rpc_id,
            outcome: Ok(Value::Null),
        }];
        let reason = ChannelFailure::new(codes::CHANNEL_CLOSED, "The channel was closed.");
        actions.extend(self.end(channel_id, reason));
        Ok(actions)
    }

    /// The opener withdrew its `open` request with `$/cancelRequest`. Returns
    /// `None` when the request names no opening channel.
    pub fn cancel_open(&mut self, session_id: &str, rpc_id: &Value) -> Option<Vec<ChannelAction>> {
        let channel_id = self
            .channels
            .iter()
            .find(|(_, channel)| {
                channel.opener.session_id == session_id
                    && matches!(&channel.phase, Phase::Opening { rpc_id: id, .. } if id == rpc_id)
            })
            .map(|(id, _)| id.clone())?;
        let reason = ChannelFailure::new(
            codes::HOST_CANCELLED,
            "The plugin process cancelled this request.",
        );
        Some(self.end(&channel_id, reason))
    }

    /// A session stopped or failed: every channel it held ends.
    pub fn session_ended(&mut self, session_id: &str) -> Vec<ChannelAction> {
        let held: Vec<String> = self
            .channels
            .iter()
            .filter(|(_, channel)| channel.sessions().any(|held| held == session_id))
            .map(|(id, _)| id.clone())
            .collect();
        held.iter()
            .flat_map(|channel_id| self.end_lost(channel_id, session_id))
            .collect()
    }

    /// A backend of `plugin_id` became ready: channels that wait for it look
    /// for it again.
    pub fn backend_ready(&self, plugin_id: &str) -> Vec<ChannelAction> {
        self.channels
            .iter()
            .filter(|(_, channel)| {
                channel.peer_plugin == plugin_id
                    && matches!(channel.phase, Phase::Opening { waiting: true, .. })
            })
            .map(|(id, _)| ChannelAction::Connect {
                channel_id: id.clone(),
            })
            .collect()
    }

    /// Gives up on channels whose peer did not start in time.
    pub fn expire(&mut self, now: Instant) -> Vec<ChannelAction> {
        let due: Vec<String> = self
            .channels
            .iter()
            .filter(|(_, channel)| {
                matches!(channel.phase, Phase::Opening { give_up_at, .. } if now >= give_up_at)
            })
            .map(|(id, _)| id.clone())
            .collect();
        due.iter()
            .flat_map(|channel_id| {
                let reason = ChannelFailure::new(
                    codes::CHANNEL_PEER_UNAVAILABLE,
                    "The other plugin did not start in time.",
                );
                self.end(channel_id, reason)
            })
            .collect()
    }

    fn count_of(&self, session_id: &str) -> usize {
        self.channels
            .values()
            .filter(|channel| channel.sessions().any(|held| held == session_id))
            .count()
    }

    /// Ends a channel because the process of `lost_session` is gone. Nothing
    /// is sent to that one.
    fn end_lost(&mut self, channel_id: &str, lost_session: &str) -> Vec<ChannelAction> {
        let reason = ChannelFailure::new(
            codes::CHANNEL_PEER_UNAVAILABLE,
            "The other plugin's process ended.",
        );
        let mut actions = self.end(channel_id, reason);
        actions.retain(|action| match action {
            ChannelAction::Reply { session_id, .. }
            | ChannelAction::Notify { session_id, .. }
            | ChannelAction::ReportOpen { session_id } => session_id != lost_session,
            _ => true,
        });
        actions
    }

    /// Removes a channel and tells its ends why: an opener that still waits
    /// gets the failure as its answer, and the ends of an open channel get
    /// `didClose`.
    fn end(&mut self, channel_id: &str, reason: ChannelFailure) -> Vec<ChannelAction> {
        let Some(channel) = self.channels.remove(channel_id) else {
            return Vec::new();
        };
        if let Phase::Opening { rpc_id, .. } = channel.phase {
            return vec![ChannelAction::Reply {
                session_id: channel.opener.session_id,
                rpc_id,
                outcome: Err(reason),
            }];
        }
        let closed = channel.sessions().map(|session_id| ChannelAction::Notify {
            session_id: session_id.to_string(),
            method: CHANNELS_DID_CLOSE,
            params: json!({
                "channelID": channel_id,
                "code": reason.code,
                "message": reason.message,
            }),
        });
        let reports = channel
            .sessions()
            .map(|session_id| ChannelAction::ReportOpen {
                session_id: session_id.to_string(),
            });
        closed.chain(reports).collect()
    }
}
