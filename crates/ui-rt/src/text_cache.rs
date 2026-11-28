//! The runtime's one text layout cache. Every layout a frame asks for (a node's layout, a component's measure and
//! paint, an editor's caret) goes through [`CachedText`], whatever the engine behind it, so a text shaped once is
//! reused by every later ask for the same text, style, width and scale under the same font stack and faces.
//!
//! The colour of a text with one colour is not part of its key: a layout shaped for one ink serves the same text in
//! another (a row's label when the row is selected), drawn in that ink ([`TextLayout::ink`]). An entry lives while a
//! frame uses it or something still holds its layout (a node's display list, an editor); the others go at the end of
//! each frame.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use craft_theme::Rgba;
use emath::{Pos2, Rect};

use crate::text::{FaceInstall, FontStack, RichText, TextEngine, TextFormat, TextLayout, TextMetrics, TextSpec};

/// The colour a one-colour text's key holds in place of its own.
const KEY_INK: Rgba = Rgba([0, 0, 0, 0]);

/// What a layout was asked for, its single ink taken out.
#[derive(Clone, PartialEq)]
enum Shape {
    Plain(TextSpec),
    Rich(RichText),
}

/// A layout ask, borrowed: the cache looks it up without a copy and makes its key only when it shapes.
#[derive(Clone, Copy)]
enum Asked<'a> {
    Plain(&'a TextSpec),
    Rich(&'a RichText),
}

impl Asked<'_> {
    /// The colour of a text set in one colour; `None` for a rich text in several.
    fn ink(self) -> Option<Rgba> {
        match self {
            Asked::Plain(spec) => Some(spec.color),
            Asked::Rich(rich) => {
                let color = rich.sections.first()?.format.color;
                rich.sections.iter().all(|s| s.format.color == color).then_some(color)
            }
        }
    }

    /// The key of the ask: a copy with its one ink replaced by [`KEY_INK`].
    fn key(self, one_ink: bool) -> Shape {
        match self {
            Asked::Plain(spec) => Shape::Plain(TextSpec { color: KEY_INK, ..spec.clone() }),
            Asked::Rich(rich) => {
                let mut rich = rich.clone();
                if one_ink {
                    for section in &mut rich.sections {
                        section.format.color = KEY_INK;
                    }
                }
                Shape::Rich(rich)
            }
        }
    }

    /// Whether `key` is this ask's key, compared in place.
    fn is(self, key: &Shape, one_ink: bool) -> bool {
        match (self, key) {
            (Asked::Plain(a), Shape::Plain(k)) => {
                let TextSpec { text, font, line_height, color: _, max_width, overflow } = a;
                *text == k.text && *font == k.font && *line_height == k.line_height && *max_width == k.max_width && *overflow == k.overflow
            }
            (Asked::Rich(a), Shape::Rich(k)) => {
                let RichText { text, sections, wrap, rtl, row_align } = a;
                *text == k.text
                    && *wrap == k.wrap
                    && *rtl == k.rtl
                    && *row_align == k.row_align
                    && sections.len() == k.sections.len()
                    && sections
                        .iter()
                        .zip(&k.sections)
                        .all(|(a, k)| a.bytes == k.bytes && a.indent == k.indent && same_format(&a.format, &k.format, one_ink))
            }
            _ => false,
        }
    }

    /// Hashes the fields that tell most texts apart; equality compares every field.
    fn hash_with(self, scale: f32) -> u64 {
        let mut h = DefaultHasher::new();
        bits(scale).hash(&mut h);
        match self {
            Asked::Plain(spec) => {
                0u8.hash(&mut h);
                spec.text.hash(&mut h);
                bits(spec.font.size).hash(&mut h);
                spec.max_width.map(bits).hash(&mut h);
            }
            Asked::Rich(rich) => {
                1u8.hash(&mut h);
                rich.text.hash(&mut h);
                bits(rich.wrap.max_width).hash(&mut h);
                rich.wrap.max_rows.hash(&mut h);
                for section in &rich.sections {
                    section.bytes.hash(&mut h);
                    section.format.face.hash(&mut h);
                    bits(section.format.size).hash(&mut h);
                }
            }
        }
        h.finish()
    }
}

/// Whether `asked` sets text as the key's `key` does: every field, the colour only when the text has several.
fn same_format(asked: &TextFormat, key: &TextFormat, one_ink: bool) -> bool {
    let TextFormat { face, size, line_height, color, background, italic, underline, strikethrough, letter_spacing, features, axes } = asked;
    *face == key.face
        && *size == key.size
        && *line_height == key.line_height
        && (one_ink || *color == key.color)
        && *background == key.background
        && *italic == key.italic
        && *underline == key.underline
        && *strikethrough == key.strikethrough
        && *letter_spacing == key.letter_spacing
        && *features == key.features
        && *axes == key.axes
}

/// The bits of `x`, one value for both zeros, as `==` compares them.
fn bits(x: f32) -> u32 {
    if x == 0.0 { 0 } else { x.to_bits() }
}

struct Entry {
    shape: Shape,
    scale: f32,
    layout: TextLayout,
    /// The ink the layout was shaped in, for a one-colour text.
    ink: Option<Rgba>,
    metrics: Option<Arc<TextMetrics>>,
    used: bool,
}

/// The layouts the runtime keeps across frames, by key hash.
#[derive(Default)]
pub(crate) struct TextCache {
    entries: HashMap<u64, Vec<Entry>>,
    /// The key hash of each kept layout, by its handle's address: [`TextEngine::metrics`] finds the entry there.
    by_handle: HashMap<usize, u64>,
    /// The engine's stack and face generations the entries were shaped under.
    generation: (u64, u64),
    /// Texts the engine shaped in this frame: asks the cache did not hold.
    shaped: u32,
}

impl TextCache {
    /// Starts a frame over `engine`: drops every entry when the engine's font stack or installed faces changed since
    /// they were shaped.
    pub(crate) fn begin(&mut self, engine: &dyn TextEngine) {
        self.shaped = 0;
        self.follow(engine);
    }

    /// Ends the frame: drops the entries it did not use that nothing else holds. Returns the texts it shaped.
    pub(crate) fn end(&mut self) -> u32 {
        let by_handle = &mut self.by_handle;
        self.entries.retain(|_, bucket| {
            bucket.retain_mut(|entry| {
                let keep = std::mem::take(&mut entry.used) || entry.layout.handle.is_shared();
                if !keep {
                    by_handle.remove(&entry.layout.handle.addr());
                }
                keep
            });
            !bucket.is_empty()
        });
        self.shaped
    }

    fn follow(&mut self, engine: &dyn TextEngine) {
        let generation = (engine.stack_generation(), engine.face_generation());
        if generation != self.generation {
            self.entries.clear();
            self.by_handle.clear();
            self.generation = generation;
        }
    }

    /// The layout `asked` for at `scale`, shaped by `make` when no entry holds it.
    fn layout(&mut self, asked: Asked<'_>, scale: f32, make: impl FnOnce() -> TextLayout) -> TextLayout {
        let ink = asked.ink();
        let hash = asked.hash_with(scale);
        let bucket = self.entries.entry(hash).or_default();
        if let Some(entry) = bucket.iter_mut().find(|e| e.scale == scale && asked.is(&e.shape, ink.is_some())) {
            entry.used = true;
            let mut layout = entry.layout.clone();
            layout.ink = ink.filter(|&ink| Some(ink) != entry.ink);
            return layout;
        }
        let layout = make();
        self.shaped += 1;
        self.by_handle.insert(layout.handle.addr(), hash);
        bucket.push(Entry { shape: asked.key(ink.is_some()), scale, layout: layout.clone(), ink, metrics: None, used: true });
        layout
    }

    fn entry_of(&mut self, layout: &TextLayout) -> Option<&mut Entry> {
        let hash = *self.by_handle.get(&layout.handle.addr())?;
        self.entries.get_mut(&hash)?.iter_mut().find(|e| e.layout.handle.ptr_eq(&layout.handle))
    }
}

/// The frame's engine behind the cache: what the runtime hands to builds and layouts.
pub(crate) struct CachedText<'a> {
    pub(crate) engine: &'a mut dyn TextEngine,
    pub(crate) cache: &'a mut TextCache,
}

impl CachedText<'_> {
    /// Drops the entries a stack or face change on the engine made stale.
    fn follow(&mut self) {
        self.cache.follow(&*self.engine);
    }
}

impl TextEngine for CachedText<'_> {
    fn layout(&mut self, spec: &TextSpec, scale: f32) -> TextLayout {
        let engine = &mut *self.engine;
        self.cache.layout(Asked::Plain(spec), scale, || engine.layout(spec, scale))
    }

    fn layout_rich(&mut self, text: &RichText, scale: f32) -> TextLayout {
        let engine = &mut *self.engine;
        self.cache.layout(Asked::Rich(text), scale, || engine.layout_rich(text, scale))
    }

    fn hit_index(&mut self, layout: &TextLayout, pos: Pos2) -> usize {
        self.engine.hit_index(layout, pos)
    }

    fn caret_rect(&mut self, layout: &TextLayout, index: usize) -> Rect {
        self.engine.caret_rect(layout, index)
    }

    fn metrics(&mut self, layout: &TextLayout) -> Arc<TextMetrics> {
        if let Some(metrics) = self.cache.entry_of(layout).and_then(|e| e.metrics.clone()) {
            return metrics;
        }
        let metrics = self.engine.metrics(layout);
        if let Some(entry) = self.cache.entry_of(layout) {
            entry.metrics = Some(Arc::clone(&metrics));
        }
        metrics
    }

    fn install_face(&mut self, face: FaceInstall) -> bool {
        let installed = self.engine.install_face(face);
        self.follow();
        installed
    }

    fn has_face(&self, family: &str) -> bool {
        self.engine.has_face(family)
    }

    fn remove_face(&mut self, family: &str) -> bool {
        let removed = self.engine.remove_face(family);
        self.follow();
        removed
    }

    fn set_stack(&mut self, stack: &FontStack) {
        self.engine.set_stack(stack);
        self.follow();
    }

    fn stack_generation(&self) -> u64 {
        self.engine.stack_generation()
    }

    fn face_generation(&self) -> u64 {
        self.engine.face_generation()
    }

    fn stack(&self) -> Option<&FontStack> {
        self.engine.stack()
    }
}
