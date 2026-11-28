//! Renaming an item: the rename field opened by the rename command or by `request_rename`. On the model the editor's
//! Enter, Escape and focus loss end the rename at event time (`RenameWatch`).

use std::rc::Rc;

use super::request;
use super::{ItemsHooks, Renaming};
use crate::contract::collection::{CollectionEvent, CollectionProps, LeadSource, Rename};
use crate::contract::{Collection, Cx};
use craft_behavior::{CancelReason, EditEvent, GestureId, Mixed};
use craft_ui_rt::{EventCx, NodeId};

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Opens the rename field of the item at `at`, with the draft the collection gives for it, else the item's text.
    pub(super) fn begin_rename(&mut self, comp: &C, cx: &mut Cx<'_, C>, at: usize) {
        let key = self.source.key(at);
        let text = self.source.text(at).map(|text| text.into_owned());
        let proposal = comp.rename_draft(&key);
        let proposed = proposal.as_ref().is_some_and(|draft| text.as_ref() != Some(draft));
        let draft = proposal.or(text).unwrap_or_default();
        let gesture = cx.core.next_gesture_id();
        let before = Rename { key: key.clone(), name: draft.clone() };
        self.events.push(CollectionEvent::Rename(EditEvent::begin(gesture, Mixed::Same(before), cx.core.label_arc(), None)));
        self.renaming = Renaming { key: Some(key), draft, gesture, focused: false, held: false, proposed };
    }

    /// A rename requested from outside (`request_rename`): the lead moves to the item, the item is revealed and its
    /// rename field opens.
    pub(super) fn requested_rename(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, layout: &C::ItemLayout) {
        let Some(key) = request::take_rename::<C::Key>(cx.context(), cx.core.id) else { return };
        if let Some(at) = self.index_of(&key)
            && !self.source.section_stop(at)
            && props.rename
            && self.can_rename(comp, &key)
        {
            self.move_lead(at, LeadSource::Keys);
            self.reveal_with(layout, at);
            self.begin_rename(comp, cx, at);
        }
    }

    /// On the model, a double click on a row's name (`ListState::ask_rename`): the row's rename field opens when the
    /// row can be renamed, else the double click activates the row.
    pub(super) fn pressed_rename(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps) {
        let Some(key) = self.model.as_mut().and_then(|run| run.rename_ask.take()) else { return };
        let Some(at) = self.index_of(&key) else { return };
        if props.rename && self.can_rename(comp, &key) {
            self.begin_rename(comp, cx, at);
        } else {
            self.events.push(CollectionEvent::Activate(key));
        }
    }
}

/// How a rename editor's edit ended at event time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RenameEndBy {
    /// Enter without Shift (Shift+Enter applies the name and goes on renaming: the collection's run takes it).
    Enter,
    Escape,
    /// The editor lost the focus, other than by Tab (Tab goes on to the next row: the collection's run takes it).
    Blur,
}

/// The end of a rename editor's edit, which its node hands to the collection at event time.
pub(crate) struct RenameEnd {
    pub(crate) by: RenameEndBy,
    /// The editor's text.
    pub(crate) text: String,
    /// The user typed: the text differs from the draft the editor opened with.
    pub(crate) typed: bool,
}

/// What a collection on the model provides to the nodes it shows: the rename editor under it hands the end of its edit
/// to it at event time, and the collection reports the rename's end to `on_event` before any build.
#[derive(Clone)]
pub(crate) struct RenameWatch(pub(crate) Rc<dyn RenameTarget>);

/// A collection on the model, as its rename editor sees it.
pub(crate) trait RenameTarget {
    /// Takes the end of the edit of `editor`, when it is the collection's open rename: queues the call that reports it
    /// and ends the rename, and gives the focus back to the collection after Enter or Escape. False for any other node.
    fn end(&self, editor: NodeId, end: &RenameEnd, cx: &mut EventCx<'_>) -> bool;
}

impl RenameWatch {
    /// Hands the end of the edit of the node `cx` handles to the collection around it, when that node is its rename
    /// editor; whether the collection took it.
    pub(crate) fn end(cx: &mut EventCx<'_>, end: &RenameEnd) -> bool {
        let node = cx.node();
        cx.provided_above::<RenameWatch>(node).is_some_and(|watch| watch.0.end(node, end, cx))
    }
}

/// The open rename of a collection on the model, as its last run showed the editor: what an end at event time reports.
pub(crate) struct OpenRename<K> {
    pub(crate) key: K,
    pub(crate) gesture: GestureId,
    /// The row's name when the rename opened.
    pub(crate) name: String,
    /// The editor opened with a draft the collection proposed (`Collection::rename_draft`): Enter commits it untyped.
    pub(crate) proposed: bool,
    pub(crate) editor: NodeId,
}

/// The rename event an end at event time reports: Enter commits a typed or proposed name and ends an untouched one with
/// no event, a focus loss commits a typed name and cancels an untouched one, Escape cancels.
pub(crate) fn end_event<K: Clone, E>(open: &OpenRename<K>, end: &RenameEnd) -> Option<CollectionEvent<K, E>> {
    let before = Mixed::Same(Rename { key: open.key.clone(), name: open.name.clone() });
    let commit = || {
        let after = Rename { key: open.key.clone(), name: end.text.clone() };
        CollectionEvent::Rename(EditEvent::commit(open.gesture, before.clone(), after))
    };
    let cancel = |reason| CollectionEvent::Rename(EditEvent::cancel(open.gesture, reason, Some(before.clone())));
    match end.by {
        RenameEndBy::Enter if end.typed || open.proposed => Some(commit()),
        RenameEndBy::Enter => None,
        RenameEndBy::Blur if end.typed => Some(commit()),
        RenameEndBy::Blur => Some(cancel(CancelReason::Blur)),
        RenameEndBy::Escape => Some(cancel(CancelReason::Escape)),
    }
}
