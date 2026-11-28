//! Step 1, env: enabled, read-only and the resolved props.

use crate::contract::Id;
use crate::contract::{Common, Component, Resolved};
use crate::runtime::commands::{CommandChain, CommandRef, ResolvedCommand};
use crate::runtime::env::{Env, Label};
use crate::style::{ComponentStyle, EnvKey, GlyphRole, accepted_variant};
use craft_theme::{ControlSize, Variant};
use std::sync::Arc;

/// What step 1 resolves.
pub(crate) struct EnvStep {
    pub enabled: bool,
    pub read_only: bool,
    pub size: ControlSize,
    pub glyphs: GlyphRole,
    /// The variant the component accepts for the one requested.
    pub variant: Variant,
    /// The variant as requested, which the style cache logs a fallback from.
    pub requested: Variant,
    pub label: Label,
    pub command: Option<Arc<ResolvedCommand>>,
}

/// The variant `asked` for, else `C`'s default in `env`, else the style's first, and the variant `C` accepts for it.
pub(crate) fn variants<C: Component>(asked: Option<Variant>, env: &Env) -> (Variant, Variant) {
    let default = <C::Style as ComponentStyle>::VARIANTS.first().copied().unwrap_or(Variant::SECONDARY);
    let requested = asked.or_else(|| C::default_variant(env)).unwrap_or(default);
    (requested, accepted_variant::<C::StyleKey, C::Style>(requested).variant)
}

/// Step 1, env: enabled = instance AND scopes AND the bound command's state; read-only = instance OR scopes;
/// size; variant; label.
/// `(requested, variant)` comes from `variants`; `resolve` resolves the bound command through the
/// window's command board in the scopes around the component (`None` where no board is reachable, a
/// face's run).
pub(crate) fn env(
    env: &Env,
    common: &Common,
    (requested, variant): (Variant, Variant),
    resolve: &mut dyn FnMut(&CommandRef) -> Option<Arc<ResolvedCommand>>,
) -> EnvStep {
    #[cfg(feature = "testing")]
    counts::count(&counts::ENV_STEPS);
    let command = common.command.as_ref().and_then(|command| resolve(command));
    let label = match (&common.label, &command) {
        (Label::Empty, Some(command)) => Label::Shared(command.label.clone()),
        (label, _) => label.resolved(&env.words),
    };
    EnvStep {
        enabled: common.enabled.unwrap_or(true) && env.enabled && command.as_ref().is_none_or(|command| command.enabled),
        read_only: common.read_only == Some(true) || env.read_only,
        size: common.size.unwrap_or(env.size),
        glyphs: common.glyphs.unwrap_or(env.glyphs),
        variant,
        requested,
        label,
        command,
    }
}

/// `Resolved` over the frame's locals.
pub(crate) fn resolved<'p>(id: Id, step: &'p EnvStep, common: &'p Common) -> Resolved<'p> {
    Resolved {
        id,
        label: step.label.as_str(),
        label_value: &step.label,
        enabled: step.enabled,
        read_only: step.read_only,
        size: step.size,
        variant: step.variant,
        selected: common.selected,
        keeps_name: common.keeps_name,
        access_key: common.access_key,
        default_stop: common.default_stop,
        focus_request: common.focus_request,
        ltr_axis: common.ltr_axis,
        sizing: common.sizing,
        pad: 0.0,
        description: common.description.as_deref(),
        tooltip: common.tooltip.as_ref(),
        doc_key: common.doc_key,
        command: step.command.as_deref(),
    }
}

/// What steps 1 and 2 of a component read besides its common props and style key, which its component key covers: the
/// env's style key, the inherited enabled, read-only, size and glyph role, the variants, the command chain its bound
/// command resolves in (only with a bound command) and the generation of the window's style caches. The bound command's
/// state is a read of the node that resolved it. A kept leaf whose inputs match the ones its last visit recorded takes
/// that visit's steps instead of running them (the thin keep, contract-rt 3.3).
pub(crate) struct StepInputs {
    env: EnvKey,
    enabled: bool,
    read_only: bool,
    size: ControlSize,
    glyphs: GlyphRole,
    variants: (Variant, Variant),
    chain: Option<CommandChain>,
    styles: u64,
}

impl StepInputs {
    /// The inputs of `C`'s steps under `env`, its bound command resolving in `chain`.
    pub(crate) fn of<C: Component>(env: &Env, common: &Common, chain: &CommandChain, styles: u64) -> StepInputs {
        StepInputs {
            env: env.key,
            enabled: env.enabled,
            read_only: env.read_only,
            size: env.size,
            glyphs: env.glyphs,
            variants: variants::<C>(common.variant, env),
            chain: common.command.is_some().then(|| chain.clone()),
            styles,
        }
    }

    /// Whether `C`'s steps under `env` read these inputs, compared without building a record.
    pub(crate) fn hold<C: Component>(&self, env: &Env, common: &Common, chain: &CommandChain, styles: u64) -> bool {
        self.env == env.key
            && self.enabled == env.enabled
            && self.read_only == env.read_only
            && self.size == env.size
            && self.glyphs == env.glyphs
            && self.styles == styles
            && self.chain.as_ref() == common.command.as_ref().map(|_| chain)
            && self.variants == variants::<C>(common.variant, env)
    }
}

/// Count trials of steps 1 and 2 (`testing`): how many times each ran, and how many kept leaves took their last visit's
/// steps instead, taken by the trial that reads them.
#[cfg(feature = "testing")]
pub(crate) mod counts {
    use std::cell::Cell;
    use std::thread::LocalKey;

    thread_local! {
        pub(crate) static ENV_STEPS: Cell<u32> = const { Cell::new(0) };
        pub(crate) static STYLE_LOOKUPS: Cell<u32> = const { Cell::new(0) };
        pub(crate) static THIN_KEEPS: Cell<u32> = const { Cell::new(0) };
    }

    pub(crate) fn count(counter: &'static LocalKey<Cell<u32>>) {
        counter.with(|n| n.set(n.get() + 1));
    }

    /// The env steps (step 1) run since the last take.
    #[doc(hidden)]
    pub fn take_env_steps() -> u32 {
        ENV_STEPS.with(|n| n.replace(0))
    }

    /// The style lookups (step 2) run since the last take.
    #[doc(hidden)]
    pub fn take_style_lookups() -> u32 {
        STYLE_LOOKUPS.with(|n| n.replace(0))
    }

    /// The kept leaves shown with their last visit's steps (the thin keep) since the last take.
    #[doc(hidden)]
    pub fn take_thin_keeps() -> u32 {
        THIN_KEEPS.with(|n| n.replace(0))
    }
}
