//! Plugin views: the event a view function receives and the result it returns.
//!
//! A tool window or settings region names a view function in `view.function`
//! ([plugin views](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/contract/v1/README.md#plugin-views)).
//! Declare it with [`Backend::view`](crate::Backend::view): the SDK reads the
//! params into a [`ViewEvent`] and answers the handler's [`ViewResult`]. View
//! and canvas nodes stay JSON values built with `json!`, shaped as
//! `plugin-ui.schema.json` describes; Core checks every result before the host
//! draws it.

use crate::error::SdkError;
use serde_json::{Map, Value};

const INVALID_EVENT: &str = "sdk.view.invalidEvent";

/// Why the host called the view function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ViewEventKind {
    /// The view became visible; answer a whole view.
    Open,
    /// The view went away. A scoped view may offer release after cleanup.
    Close,
    Click,
    Change,
    Select,
    Activate,
    Viewport,
    /// The view's width stopped changing, for a view with a canvas whose
    /// `on` lists `resize`; [`ViewEvent::width`] is the new width.
    Resize,
    /// The effective or draft setting values changed.
    Settings,
    /// Backend invalidation of this instance.
    Refresh,
    /// A lazy branch changed its expanded state.
    Expand,
    /// The viewport reached the next page.
    LoadMore,
    /// The user shared a final reply with the originating tool-window button.
    AgentReply,
    /// The user authorized the first proposal in a pair of dedicated sessions.
    AgentRelayStart,
    /// A single completed answer, addressed to its proposal.
    AgentRelayReply,
    /// The user or host revoked the run, addressed to its run ID.
    AgentRelayStop,
}

impl ViewEventKind {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "open" => Self::Open,
            "close" => Self::Close,
            "click" => Self::Click,
            "change" => Self::Change,
            "select" => Self::Select,
            "activate" => Self::Activate,
            "viewport" => Self::Viewport,
            "resize" => Self::Resize,
            "settings" => Self::Settings,
            "refresh" => Self::Refresh,
            "expand" => Self::Expand,
            "loadMore" => Self::LoadMore,
            "agentReply" => Self::AgentReply,
            "agentRelayStart" => Self::AgentRelayStart,
            "agentRelayReply" => Self::AgentRelayReply,
            "agentRelayStop" => Self::AgentRelayStop,
            _ => return None,
        })
    }
}

/// The declaration being drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewSurface {
    ToolWindow(String),
    SettingRegion(String),
}

/// The visible part of a canvas, in view-box coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// An `agentDraft` button field. The host owns agent choice, sending and sharing back.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AgentDraft {
    /// Opaque to the host. Use distinct keys for conversations with different readers.
    pub thread: String,
    /// Optional opaque agentTarget selection. Omit to choose in the native sheet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recipient: Option<String>,
    /// Editable text, at most 32,768 characters.
    pub text: String,
}

/// An inert proposal for one step of a host-authorized tool-window exchange.
/// The host selects and owns both sessions. See the UI contract for bounds.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AgentRelay {
    /// One fresh ID per authorization, unchanged through at most six steps.
    pub run: String,
    /// Starting at 1, alternate between the selected participants.
    pub step: u8,
    /// Bind the request to an open document, never a filesystem path.
    #[serde(rename = "documentID")]
    pub document_id: String,
    /// The snapshot used for this request.
    pub version: u64,
    /// Exact input for this step.
    pub text: String,
}

/// A proposal without a document. Requires agent_workspace_relays and user consent.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "scope", rename = "workspace")]
pub struct WorkspaceRelay {
    /// Stable for this authorization only.
    pub run: String,
    /// Alternating participant step, 1 through 6.
    pub step: u8,
    /// Exact input to this turn.
    pub text: String,
}

/// The params of one call to a view function.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ViewEvent {
    pub kind: ViewEventKind,
    /// Offer an agent draft only on tool-window views where the host opts in.
    pub agent_drafts: bool,
    /// True for native participant controls and click-to-preview buttons.
    pub agent_picker: bool,
    /// True only when the host offers scoped, user-authorized relays.
    pub agent_relays: bool,
    /// Also supports a workspace-scoped proposal without a document.
    pub agent_workspace_relays: bool,
    /// Host-chosen; each [`ViewEventKind::Open`] starts a new instance.
    pub instance: String,
    pub surface: ViewSurface,
    /// Interface language tag, such as `en` or `zh-Hans`; return view text in it.
    pub language: String,
    /// Saved setting values in force, by setting ID.
    pub effective: Map<String, Value>,
    /// Values changed in the open settings window but not applied; empty in a tool window.
    pub draft: Map<String, Value>,
    /// The node acted on: the group inside a canvas, the tree for an item.
    pub node: Option<String>,
    /// A click inside a canvas, and a viewport event: the canvas ID.
    pub canvas: Option<String>,
    /// A change's new control value, or user-shared text on an AgentReply event.
    pub value: Option<Value>,
    /// A change of a control bound to a setting: the setting ID.
    pub setting: Option<String>,
    /// A select or activate event: the tree item ID.
    pub item: Option<String>,
    /// Opaque continuation of a tree load-more event.
    pub cursor: Option<String>,
    pub viewport: Option<Viewport>,
    /// The width in points the host lays the view out in, on every event
    /// from a host that reports it. List `resize` in a canvas's `on` only
    /// when it is present: a host without it may refuse the canvas.
    pub width: Option<f64>,
}

impl ViewEvent {
    /// Reads the params the host sent; fails with `sdk.view.invalidEvent`
    /// when a required field is missing or a field has the wrong type. An
    /// optional field that is `null` counts as absent.
    pub fn parse(params: &Value) -> Result<Self, SdkError> {
        let invalid = || SdkError::new(INVALID_EVENT, "Invalid view event.");
        let object = params.as_object().ok_or_else(invalid)?;
        let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_string);
        let string = |fields: &Map<String, Value>, key: &str| match fields.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(invalid()),
        };
        let optional = |key: &str| string(object, key);
        let kind = text("event")
            .and_then(|name| ViewEventKind::parse(&name))
            .ok_or_else(invalid)?;
        let surface = object
            .get("surface")
            .and_then(Value::as_object)
            .ok_or_else(invalid)?;
        let surface = match (
            string(surface, "toolWindowID")?,
            string(surface, "settingRegionID")?,
        ) {
            (Some(id), None) => ViewSurface::ToolWindow(id),
            (None, Some(id)) => ViewSurface::SettingRegion(id),
            _ => return Err(invalid()),
        };
        let settings = object
            .get("settings")
            .and_then(Value::as_object)
            .ok_or_else(invalid)?;
        let values = |key: &str| {
            settings
                .get(key)
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(invalid)
        };
        let viewport = match object.get("viewport") {
            None | Some(Value::Null) => None,
            Some(viewport) => {
                let number = |key: &str| {
                    viewport
                        .get(key)
                        .and_then(Value::as_f64)
                        .ok_or_else(invalid)
                };
                Some(Viewport {
                    x: number("x")?,
                    y: number("y")?,
                    width: number("width")?,
                    height: number("height")?,
                })
            }
        };
        let width = match object.get("width") {
            None | Some(Value::Null) => None,
            Some(width) => Some(width.as_f64().ok_or_else(invalid)?),
        };
        let value = match object.get("value") {
            None | Some(Value::Null) => None,
            Some(value @ (Value::String(_) | Value::Bool(_) | Value::Number(_))) => {
                Some(value.clone())
            }
            Some(_) => return Err(invalid()),
        };
        let agent_drafts = match object.get("agentDrafts") {
            None | Some(Value::Null) => false,
            Some(flag) => flag.as_bool().ok_or_else(invalid)?,
        };
        let agent_picker = match object.get("agentPicker") {
            None | Some(Value::Null) => false,
            Some(flag) => flag.as_bool().ok_or_else(invalid)?,
        };
        if agent_picker && !agent_drafts {
            return Err(invalid());
        }
        let agent_relays = match object.get("agentRelays") {
            None | Some(Value::Null) => false,
            Some(flag) => flag.as_bool().ok_or_else(invalid)?,
        };
        let agent_workspace_relays = match object.get("agentWorkspaceRelays") {
            None | Some(Value::Null) => false,
            Some(flag) => flag.as_bool().ok_or_else(invalid)?,
        };
        if agent_workspace_relays && !agent_relays {
            return Err(invalid());
        }
        let node = optional("node")?;
        if agent_relays && !matches!(surface, ViewSurface::ToolWindow(_)) {
            return Err(invalid());
        }
        if matches!(
            kind,
            ViewEventKind::AgentRelayStart
                | ViewEventKind::AgentRelayStop
                | ViewEventKind::AgentRelayReply
        ) {
            let valid_value = if kind == ViewEventKind::AgentRelayReply {
                value
                    .as_ref()
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            } else {
                value.is_none()
            };
            if !agent_relays || node.as_deref().is_none_or(str::is_empty) || !valid_value {
                return Err(invalid());
            }
        }
        if (agent_drafts && !matches!(surface, ViewSurface::ToolWindow(_)))
            || (kind == ViewEventKind::AgentReply
                && (!agent_drafts
                    || node.as_deref().is_none_or(str::is_empty)
                    || value
                        .as_ref()
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)))
        {
            return Err(invalid());
        }
        Ok(Self {
            kind,
            agent_drafts,
            agent_picker,
            agent_relays,
            agent_workspace_relays,
            instance: text("instance").ok_or_else(invalid)?,
            surface,
            language: text("language").ok_or_else(invalid)?,
            effective: values("effective")?,
            draft: values("draft")?,
            node,
            canvas: optional("canvas")?,
            value,
            setting: optional("setting")?,
            item: optional("item")?,
            cursor: optional("cursor")?,
            viewport,
            width,
        })
    }
}

/// What a view function answers. The first result after
/// [`ViewEventKind::Open`] is a whole view.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewResult {
    /// The whole view: its nodes, top to bottom.
    View(Vec<Value>),
    /// Edits to the view the host is drawing, applied in order.
    Patches(Vec<Patch>),
    /// Nothing changed.
    Unchanged,
}

/// What a [scoped view](crate::Backend::scoped_view) answers. A separate
/// type keeps existing exhaustive matches on [`ViewResult`] valid.
#[derive(Clone, Debug, PartialEq)]
pub enum ScopedViewResult {
    /// Forward the ordinary view result without offering to stop the backend.
    Keep(ViewResult),
    /// Offer to stop after cleanup on this tool-window close only.
    ReleaseBackend,
}

impl From<ViewResult> for Value {
    fn from(result: ViewResult) -> Self {
        let mut object = Map::new();
        match result {
            ViewResult::View(nodes) => {
                object.insert("view".to_string(), Value::Array(nodes));
            }
            ViewResult::Patches(patches) => {
                let patches = patches.into_iter().map(Value::from).collect();
                object.insert("patches".to_string(), Value::Array(patches));
            }
            ViewResult::Unchanged => {}
        }
        Value::Object(object)
    }
}

/// One edit, addressed by node ID within the host controls, or within one
/// canvas scene ([`Patch::in_canvas`]) or one tree's items ([`Patch::in_tree`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Patch(Map<String, Value>);

impl Patch {
    fn new(op: &str, id: Option<&str>) -> Self {
        let mut patch = Map::new();
        patch.insert("op".to_string(), Value::from(op));
        if let Some(id) = id {
            patch.insert("id".to_string(), Value::from(id));
        }
        Self(patch)
    }

    fn with(mut self, key: &str, value: Value) -> Self {
        self.0.insert(key.to_string(), value);
        self
    }

    /// Merges `fields`, a JSON object, into the node; a `null` field removes it.
    pub fn set(id: &str, fields: Value) -> Self {
        Self::new("set", Some(id)).with("fields", fields)
    }

    /// Swaps the node, with its subtree, for `node`.
    pub fn replace(id: &str, node: Value) -> Self {
        Self::new("replace", Some(id)).with("node", node)
    }

    /// Deletes the node and its subtree.
    pub fn remove(id: &str) -> Self {
        Self::new("remove", Some(id))
    }

    /// Adds `node` at the end of the top level; see [`Patch::under`] and [`Patch::at`].
    pub fn insert(node: Value) -> Self {
        Self::new("insert", None).with("node", node)
    }

    /// An insert into the children of `parent`.
    pub fn under(self, parent: &str) -> Self {
        self.with("parent", Value::from(parent))
    }

    /// An insert at `index` instead of the end.
    pub fn at(self, index: usize) -> Self {
        self.with("index", Value::from(index))
    }

    /// Addresses the nodes of canvas `canvas`.
    pub fn in_canvas(self, canvas: &str) -> Self {
        self.with("canvas", Value::from(canvas))
    }

    /// Addresses the items of tree `tree`.
    pub fn in_tree(self, tree: &str) -> Self {
        self.with("tree", Value::from(tree))
    }
}

impl From<Patch> for Value {
    fn from(patch: Patch) -> Self {
        Value::Object(patch.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(extra: Value) -> Value {
        let mut params = json!({
            "event": "change",
            "instance": "i1",
            "surface": { "settingRegionID": "otp" },
            "language": "zh-Hans",
            "settings": { "effective": { "otpRelease": "26" }, "draft": { "otpRelease": "27" } },
        });
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    }

    #[test]
    fn relay_events_are_scoped_and_payloads_are_distinct() {
        let workspace = WorkspaceRelay {
            run: "r1".into(),
            step: 1,
            text: "Plan".into(),
        };
        assert_eq!(
            json!(workspace),
            json!({"run":"r1","step":1,"scope":"workspace","text":"Plan"})
        );
        let mut free = event(json!({"surface":{"toolWindowID":"x"},"agentWorkspaceRelays":true}));
        assert!(ViewEvent::parse(&free).is_err());
        free["agentRelays"] = json!(true);
        assert!(ViewEvent::parse(&free).unwrap().agent_workspace_relays);
        let proposal = AgentRelay {
            run: "r1".into(),
            step: 1,
            document_id: "d1".into(),
            version: 2,
            text: "Record".into(),
        };
        assert_eq!(
            json!(proposal),
            json!({"run":"r1","step":1,"documentID":"d1","version":2,"text":"Record"})
        );
        assert!(!ViewEvent::parse(&event(json!({}))).unwrap().agent_relays);
        for name in ["agentRelayStart", "agentRelayReply", "agentRelayStop"] {
            let mut payload = event(
                json!({"event":name,"agentRelays":true,"node":"n1","surface":{"toolWindowID":"test"}}),
            );
            if name == "agentRelayReply" {
                payload["value"] = json!("a");
            }
            assert!(ViewEvent::parse(&payload).unwrap().agent_relays);
            for (field, value) in [
                ("node", json!("")),
                ("agentRelays", json!(false)),
                ("agentRelays", json!(1)),
                ("value", json!(true)),
                ("surface", json!({"settingRegionID":"test"})),
            ] {
                let mut wrong = payload.clone();
                wrong[field] = value;
                assert!(ViewEvent::parse(&wrong).is_err());
            }
            payload["value"] = if name == "agentRelayReply" {
                json!("   ")
            } else {
                json!("wrong")
            };
            assert!(ViewEvent::parse(&payload).is_err());
        }
    }

    #[test]
    fn picker_requires_a_draft_capable_tool_window() {
        let mut choice = event(
            json!({"event":"change","agentDrafts":true,"agentPicker":true,
            "surface":{"toolWindowID":"station"},"node":"recipient","value":"second.abcdef012345678900000000"}),
        );
        let parsed = ViewEvent::parse(&choice).unwrap();
        assert!(parsed.agent_picker);
        let selected = AgentDraft {
            thread: "diagnostic".into(),
            text: "Explain".into(),
            recipient: parsed.value.and_then(|v| v.as_str().map(str::to_owned)),
        };
        assert_eq!(json!(selected)["recipient"], choice["value"]);
        choice["agentPicker"] = json!("true");
        assert!(ViewEvent::parse(&choice).is_err());
        choice["agentPicker"] = json!(true);
        choice["agentDrafts"] = json!(false);
        assert!(ViewEvent::parse(&choice).is_err());
    }

    #[test]
    fn agent_reply_is_an_explicit_tool_window_event() {
        let mut reply = event(json!({"event":"agentReply","agentDrafts":true,
            "surface":{"toolWindowID":"example"},"node":"question.1","value":"answer"}));
        let parsed = ViewEvent::parse(&reply).unwrap();
        assert!(parsed.agent_drafts);
        assert_eq!(parsed.kind, ViewEventKind::AgentReply);
        assert_eq!(parsed.value, Some(json!("answer")));
        let draft = AgentDraft {
            recipient: None,
            thread: "review".into(),
            text: "ask".into(),
        };
        assert_eq!(json!(draft), json!({"thread":"review","text":"ask"}));
        for name in ["agentDrafts", "value", "node"] {
            let mut bad = reply.clone();
            bad[name] = Value::Null;
            assert!(ViewEvent::parse(&bad).is_err());
        }
        reply["surface"] = json!({"settingRegionID":"other"});
        assert!(ViewEvent::parse(&reply).is_err());
        assert!(!ViewEvent::parse(&event(json!({}))).unwrap().agent_drafts);
    }

    #[test]
    fn reads_every_field_the_host_sends() {
        let parsed = ViewEvent::parse(&event(json!({
            "node": "otp", "setting": "otpRelease", "value": "27",
            "viewport": { "x": 0, "y": 10.5, "width": 1200, "height": 640 },
            "width": 612,
        })))
        .unwrap();
        assert_eq!(parsed.kind, ViewEventKind::Change);
        assert_eq!(parsed.surface, ViewSurface::SettingRegion("otp".into()));
        assert_eq!(parsed.language, "zh-Hans");
        assert_eq!(parsed.draft["otpRelease"], "27");
        assert_eq!(parsed.setting.as_deref(), Some("otpRelease"));
        assert_eq!(parsed.value, Some(json!("27")));
        assert_eq!(parsed.viewport.unwrap().y, 10.5);
        assert_eq!(parsed.width, Some(612.0));
        assert_eq!(parsed.item, None);
        // An optional field sent as null counts as absent.
        let absent = ViewEvent::parse(&event(
            json!({ "node": null, "value": null, "viewport": null, "width": null }),
        ))
        .unwrap();
        assert_eq!(
            (absent.node, absent.value, absent.viewport, absent.width),
            (None, None, None, None)
        );
        let resize = ViewEvent::parse(&event(json!({ "event": "resize", "width": 340 }))).unwrap();
        assert_eq!(
            (resize.kind, resize.width),
            (ViewEventKind::Resize, Some(340.0))
        );
    }

    #[test]
    fn refuses_events_without_their_required_shape() {
        for params in [
            json!(null),
            event(json!({ "event": "hover" })),
            event(json!({ "surface": { "toolWindowID": "a", "settingRegionID": "b" } })),
            event(json!({ "surface": { "toolWindowID": "a", "settingRegionID": 3 } })),
            event(json!({ "surface": {} })),
            event(json!({ "settings": { "effective": {} } })),
            event(json!({ "node": 3 })),
            event(json!({ "value": ["a"] })),
            event(json!({ "viewport": { "x": 0 } })),
            event(json!({ "width": "wide" })),
        ] {
            let error = ViewEvent::parse(&params).unwrap_err();
            assert_eq!(error.code(), INVALID_EVENT, "{params}");
        }
    }

    #[test]
    fn results_and_patches_serialize_as_the_schema_names_them() {
        assert_eq!(Value::from(ViewResult::Unchanged), json!({}));
        assert_eq!(
            Value::from(ViewResult::View(vec![
                json!({ "type": "label", "text": "a" })
            ])),
            json!({ "view": [{ "type": "label", "text": "a" }] })
        );
        let patches = ViewResult::Patches(vec![
            Patch::set("filter", json!({ "enabled": false })),
            Patch::remove("guava").in_canvas("graph"),
            Patch::insert(json!({ "id": "web", "label": "web" }))
                .in_tree("modules")
                .under("app")
                .at(0),
            Patch::replace(
                "refresh",
                json!({ "type": "button", "id": "refresh", "text": "Stop" }),
            ),
        ]);
        assert_eq!(
            Value::from(patches),
            json!({ "patches": [
                { "op": "set", "id": "filter", "fields": { "enabled": false } },
                { "op": "remove", "id": "guava", "canvas": "graph" },
                { "op": "insert", "node": { "id": "web", "label": "web" }, "tree": "modules", "parent": "app", "index": 0 },
                { "op": "replace", "id": "refresh", "node": { "type": "button", "id": "refresh", "text": "Stop" } },
            ] })
        );
    }
}
