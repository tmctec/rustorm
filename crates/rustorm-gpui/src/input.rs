//! [`TextInput`]: the one text widget of the window, single-line for the
//! filters and form fields, multi-line with ssh_config highlighting and
//! keyword completion for the editor.
//!
//! Adapted from gpui 0.2.2's `examples/input.rs` (Apache-2.0): the same
//! `EntityInputHandler` wiring, extended to several lines, colored runs,
//! a completion hint after the cursor, and the editor's Space and
//! Ctrl+Space behavior.

use std::ops::Range;

use gpui::{
    actions, div, fill, point, prelude::*, px, relative, size, App, Bounds, ClipboardItem, Context,
    CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use rustorm_core::{complete_line, lex_document, swap_value, SpanKind};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::Theme;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocumentStart,
        DocumentEnd,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWord,
        DeleteToLineStart,
        Undo,
        Redo,
        BackTab,
        Paste,
        Cut,
        Copy,
        Enter,
        Tab,
        Escape,
        Space,
        CtrlSpace,
    ]
);

/// The key context every [`TextInput`] sets.
pub const CONTEXT: &str = "TextInput";

/// Binds the text keys of every [`TextInput`].
pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("secondary-a", SelectAll, c),
        KeyBinding::new("secondary-v", Paste, c),
        KeyBinding::new("secondary-c", Copy, c),
        KeyBinding::new("secondary-x", Cut, c),
        KeyBinding::new("secondary-z", Undo, c),
        KeyBinding::new("secondary-shift-z", Redo, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("shift-tab", BackTab, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("escape", Escape, c),
        KeyBinding::new("space", Space, Some("TextInput && code")),
        KeyBinding::new("ctrl-space", CtrlSpace, Some("TextInput && code")),
    ]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("alt-left", WordLeft, c),
            KeyBinding::new("alt-right", WordRight, c),
            KeyBinding::new("alt-shift-left", SelectWordLeft, c),
            KeyBinding::new("alt-shift-right", SelectWordRight, c),
            KeyBinding::new("alt-backspace", DeleteWord, c),
            KeyBinding::new("cmd-backspace", DeleteToLineStart, c),
            KeyBinding::new("cmd-left", Home, c),
            KeyBinding::new("cmd-right", End, c),
            KeyBinding::new("cmd-shift-left", SelectHome, c),
            KeyBinding::new("cmd-shift-right", SelectEnd, c),
            KeyBinding::new("cmd-up", DocumentStart, c),
            KeyBinding::new("cmd-down", DocumentEnd, c),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-left", WordLeft, c),
            KeyBinding::new("ctrl-right", WordRight, c),
            KeyBinding::new("ctrl-shift-left", SelectWordLeft, c),
            KeyBinding::new("ctrl-shift-right", SelectWordRight, c),
            KeyBinding::new("ctrl-backspace", DeleteWord, c),
            KeyBinding::new("ctrl-home", DocumentStart, c),
            KeyBinding::new("ctrl-end", DocumentEnd, c),
        ]);
    }
}

/// What a [`TextInput`] reports to the view that owns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    /// The text changed by typing, paste, cut or completion.
    Changed,
    /// Return in a single-line field.
    Submit,
    /// Tab in a single-line field.
    Tab,
    /// Shift+Tab in a single-line field.
    BackTab,
    /// Escape.
    Cancel,
}

/// A text field. Offsets are UTF-8 byte offsets into [`TextInput::text`].
pub struct TextInput {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    /// Several lines, ssh_config highlighting and completion.
    code: bool,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// Each line's shape and byte start, from the last paint.
    last_lines: Vec<(usize, ShapedLine)>,
    last_bounds: Option<Bounds<Pixels>>,
    line_height: Pixels,
    is_selecting: bool,
    /// Room below the last line, so it can scroll to the top.
    pub tail_room: Pixels,
    /// The completion hint the editor shows after the cursor.
    ghost: Option<String>,
    /// Whether the field takes input.
    pub enabled: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Where the last typed character ended; typing on from there joins
    /// the same undo step.
    typed_to: Option<usize>,
}

/// The text and selection an undo step restores.
type Snapshot = (String, Range<usize>);

/// Undo steps a field keeps.
const UNDO_STEPS: usize = 200;

impl EventEmitter<InputEvent> for TextInput {}

impl TextInput {
    /// A single-line field with `placeholder` shown while empty.
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>) -> TextInput {
        TextInput {
            focus_handle: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            code: false,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_lines: Vec::new(),
            last_bounds: None,
            line_height: px(18.),
            is_selecting: false,
            tail_room: px(0.),
            ghost: None,
            enabled: true,
            undo: Vec::new(),
            redo: Vec::new(),
            typed_to: None,
        }
    }

    /// The multi-line config editor.
    pub fn code(cx: &mut Context<Self>) -> TextInput {
        TextInput {
            code: true,
            ..TextInput::new(cx, "")
        }
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.content
    }

    /// Replaces the text and puts the cursor at its end, without an
    /// [`InputEvent::Changed`]; the owner calls it to show model state.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.content != text {
            self.content = text.to_string();
            let end = self.content.len();
            self.selected_range = end..end;
            self.selection_reversed = false;
            self.marked_range = None;
            self.ghost = None;
            self.undo.clear();
            self.redo.clear();
            self.typed_to = None;
            cx.notify();
        }
    }

    /// Records the text for undo before an edit.
    fn record(&mut self) {
        self.typed_to = None;
        self.redo.clear();
        self.undo.push((self.content.clone(), self.selected_range.clone()));
        if self.undo.len() > UNDO_STEPS {
            self.undo.remove(0);
        }
    }

    /// Goes back one edit, or forward when `redo`.
    fn step_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some((text, selected)) = from.pop().filter(|_| self.enabled) else {
            return;
        };
        to.push((std::mem::replace(&mut self.content, text), self.selected_range.clone()));
        self.selected_range = self.fit(selected);
        self.selection_reversed = false;
        self.marked_range = None;
        self.typed_to = None;
        self.changed(cx);
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(false, cx);
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(true, cx);
    }

    /// The selection as byte offsets, start before end.
    pub fn selection(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    /// The selection as character offsets, start before end.
    pub fn char_selection(&self) -> (usize, usize) {
        let c = |b: usize| self.content[..b].chars().count();
        (c(self.selected_range.start), c(self.selected_range.end))
    }

    /// Selects byte range `range` of the text.
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.selected_range = self.fit(range);
        self.selection_reversed = false;
        cx.notify();
    }

    /// Selects the whole text.
    pub fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.select_range(0..self.content.len(), cx);
    }

    /// Puts the cursor at the start of 1-based line `line`.
    pub fn cursor_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let at = line_start(&self.content, line.saturating_sub(1));
        self.select_range(at..at, cx);
    }

    /// The closest byte offset to `at` that is inside the text and between
    /// two characters.
    fn fit_offset(&self, at: usize) -> usize {
        let mut at = at.min(self.content.len());
        while !self.content.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    /// `range` with both ends fitted to the text, start before end. Every
    /// range from outside goes through here: a slice out of range inside a
    /// macOS text callback aborts the process.
    fn fit(&self, range: Range<usize>) -> Range<usize> {
        let (a, b) = (self.fit_offset(range.start), self.fit_offset(range.end));
        a.min(b)..a.max(b)
    }

    /// `text` as the field takes it: on one line outside the editor.
    fn accepted(&self, text: &str) -> String {
        if self.code {
            text.to_string()
        } else {
            text.replace('\n', " ")
        }
    }

    /// The bytes new text replaces: `range_utf16`, else the composed text,
    /// else the selection.
    fn target_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        let range = match range_utf16 {
            Some(r) => self.range_from_utf16(&r),
            None => self.marked_range.clone().unwrap_or(self.selected_range.clone()),
        };
        self.fit(range)
    }

    /// The 1-based line holding the cursor.
    pub fn cursor_line(&self) -> usize {
        self.content[..self.cursor_offset()].matches('\n').count() + 1
    }

    /// The cursor's byte offset.
    pub fn cursor(&self) -> usize {
        self.cursor_offset()
    }

    /// The cursor's column, in characters from 0.
    pub fn cursor_column(&self) -> usize {
        self.line_and_col(self.cursor_offset()).1
    }

    /// The completion hint shown after the cursor, as the editor offers it.
    pub fn ghost(&self) -> Option<&str> {
        self.ghost.as_deref()
    }

    /// The pixel height of one line, from the last paint.
    pub fn line_height(&self) -> Pixels {
        self.line_height
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.update_ghost();
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn update_ghost(&mut self) {
        self.ghost = None;
        if !self.code || !self.selected_range.is_empty() {
            return;
        }
        let (line, col) = self.line_and_col(self.cursor_offset());
        if let Some(c) = complete_line(line, col) {
            self.ghost = Some(c.ghost(line));
        }
    }

    /// The line holding byte `at` and `at`'s column in characters.
    fn line_and_col(&self, at: usize) -> (&str, usize) {
        let start = self.content[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.content[at..].find('\n').map_or(self.content.len(), |i| at + i);
        (&self.content[start..end], self.content[start..at].chars().count())
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn vertical(&self, delta: isize) -> usize {
        let at = self.cursor_offset();
        let (_, col) = self.line_and_col(at);
        let line = self.content[..at].matches('\n').count() as isize + delta;
        let lines = self.content.matches('\n').count() as isize + 1;
        if line < 0 {
            return 0;
        }
        if line >= lines {
            return self.content.len();
        }
        let start = line_start(&self.content, line as usize);
        let end = self.content[start..].find('\n').map_or(self.content.len(), |i| start + i);
        let text = &self.content[start..end];
        start + text.char_indices().nth(col).map_or(text.len(), |(b, _)| b)
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(if self.code { self.vertical(-1) } else { 0 }, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(if self.code { self.vertical(1) } else { self.content.len() }, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(-1), cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(1), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx)
    }

    fn line_begin(&self) -> usize {
        self.content[..self.cursor_offset()].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        let at = self.cursor_offset();
        self.content[at..].find('\n').map_or(self.content.len(), |i| at + i)
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_begin(), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_end(), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_begin(), cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_end(), cx);
    }

    fn document_start(&mut self, _: &DocumentStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn document_end(&mut self, _: &DocumentEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    /// The start of the word before `at`.
    fn previous_word(&self, at: usize) -> usize {
        self.content[..at]
            .unicode_word_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    /// The end of the word after `at`.
    fn next_word(&self, at: usize) -> usize {
        self.content[at..]
            .unicode_word_indices()
            .next()
            .map_or(self.content.len(), |(i, w)| at + i + w.len())
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.previous_word(self.cursor_offset()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next_word(self.cursor_offset()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_word(self.cursor_offset()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_word(self.cursor_offset()), cx);
    }

    fn delete_word(&mut self, _: &DeleteWord, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_word(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_to_line_start(&mut self, _: &DeleteToLineStart, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.line_begin(), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.code {
            self.replace_text_in_range(None, "\n", window, cx);
        } else {
            cx.emit(InputEvent::Submit);
        }
    }

    fn tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.code {
            self.replace_text_in_range(None, "    ", window, cx);
        } else {
            cx.emit(InputEvent::Tab);
        }
    }

    fn back_tab(&mut self, _: &BackTab, _: &mut Window, cx: &mut Context<Self>) {
        if !self.code {
            cx.emit(InputEvent::BackTab);
        }
    }

    fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Cancel);
        cx.propagate();
    }

    /// Space in the editor: accepts the keyword completion when the line
    /// has one (keyword, a space and its usual value, selected), else
    /// types a space.
    pub fn space(&mut self, _: &Space, window: &mut Window, cx: &mut Context<Self>) {
        if !self.accept_completion(cx) {
            self.replace_text_in_range(None, " ", window, cx);
        }
    }

    /// Accepts the completion at the cursor; false when there is none.
    pub fn accept_completion(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.enabled || !self.code || !self.selected_range.is_empty() {
            return false;
        }
        let at = self.cursor_offset();
        let (line, col) = self.line_and_col(at);
        let Some(completion) = complete_line(line, col) else {
            return false;
        };
        let accepted = completion.accept(line);
        let len = line.len();
        self.record();
        let start = self.content[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = start + len;
        self.content.replace_range(start..end, &accepted.line);
        self.marked_range = None;
        let byte = |c: usize| {
            start
                + accepted
                    .line
                    .char_indices()
                    .nth(c)
                    .map_or(accepted.line.len(), |(b, _)| b)
        };
        self.selected_range = match accepted.select {
            Some(r) => byte(r.start)..byte(r.end),
            None => byte(accepted.cursor)..byte(accepted.cursor),
        };
        self.selection_reversed = false;
        self.changed(cx);
        true
    }

    /// Ctrl+Space: swaps a yes/no or fixed-choice value under the cursor
    /// to the next one, selected.
    pub fn ctrl_space(&mut self, _: &CtrlSpace, _: &mut Window, cx: &mut Context<Self>) {
        self.swap(cx);
    }

    /// The Ctrl+Space swap; false when the cursor is on no such value.
    pub fn swap(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.enabled {
            return false;
        }
        let at = self.cursor_offset();
        let (line, col) = self.line_and_col(at);
        let Some((value, next)) = swap_value(line, col) else {
            return false;
        };
        let start = self.content[..at].rfind('\n').map_or(0, |i| i + 1);
        let line = line.to_string();
        let byte = |c: usize| start + line.char_indices().nth(c).map_or(line.len(), |(b, _)| b);
        let range = byte(value.start)..byte(value.end);
        self.record();
        self.content.replace_range(range.clone(), next);
        self.marked_range = None;
        self.selected_range = range.start..range.start + next.len();
        self.selection_reversed = false;
        self.changed(cx);
        true
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled {
            return;
        }
        window.focus(&self.focus_handle);
        let at = self.index_for_mouse_position(event.position);
        match event.click_count {
            2 => {
                // The word, space or punctuation under the click.
                let word = self
                    .content
                    .split_word_bound_indices()
                    .find(|(i, w)| at < i + w.len())
                    .map_or(at..at, |(i, w)| i..i + w.len());
                return self.select_range(word, cx);
            }
            3 => {
                self.move_to(at, cx);
                return self.select_range(self.line_begin()..self.line_end(), cx);
            }
            _ => {}
        }
        self.is_selecting = true;
        if event.modifiers.shift {
            self.select_to(at, cx);
        } else {
            self.move_to(at, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.update_ghost();
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        // An empty field paints its placeholder, which is not text.
        if self.content.is_empty() || self.last_lines.is_empty() || position.y < bounds.top() {
            return 0;
        }
        let row = ((position.y - bounds.top()) / self.line_height).floor() as usize;
        // The text can be newer than the painted lines.
        self.fit_offset(match self.last_lines.get(row) {
            Some((start, line)) => start + line.closest_index_for_x(position.x - bounds.left()),
            None => self.content.len(),
        })
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.update_ghost();
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        utf8_offset(&self.content, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

/// The byte offset in `text` of UTF-16 offset `offset`: the end of `text`
/// past it, and the end of the character when `offset` is inside one.
fn utf8_offset(text: &str, offset: usize) -> usize {
    let mut utf8_offset = 0;
    let mut utf16_count = 0;
    for ch in text.chars() {
        if utf16_count >= offset {
            break;
        }
        utf16_count += ch.len_utf16();
        utf8_offset += ch.len_utf8();
    }
    utf8_offset
}

/// The byte offset where 0-based line `line` of `text` starts.
fn line_start(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    text.match_indices('\n')
        .nth(line - 1)
        .map_or(text.len(), |(i, _)| i + 1)
}

impl EntityInputHandler for TextInput {
    /// The text of `range_utf16`, or none when the text has no such range.
    /// It never reports an adjusted range: gpui 0.2.2 writes that through
    /// AppKit's `actualRange` pointer, which may be null.
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        if self.range_to_utf16(&range) != range_utf16 {
            return None;
        }
        self.content.get(range).map(str::to_string)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        let new_text = self.accepted(new_text);
        let range = self.target_range(range_utf16);
        if self.marked_range.is_none() {
            // A run of typed characters is one undo step; a space or a
            // line break starts the next.
            let typed = range.is_empty() && new_text.chars().count() == 1;
            if !(typed && self.typed_to == Some(range.start) && !new_text.starts_with(char::is_whitespace)) {
                self.record();
            }
            self.typed_to = typed.then(|| range.start + new_text.len());
        }
        self.content.replace_range(range.clone(), &new_text);
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        let range = self.target_range(range_utf16);
        let new_text = self.accepted(new_text);
        if self.marked_range.is_none() {
            self.record();
        }
        self.content.replace_range(range.clone(), &new_text);
        self.marked_range = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        // The new selection counts from the start of the composed text.
        let end = new_text.len();
        let selected = new_selected_range_utf16
            .map_or(end..end, |r| utf8_offset(&new_text, r.start)..utf8_offset(&new_text, r.end));
        self.selected_range = self.fit(range.start + selected.start..range.start + selected.end);
        self.selection_reversed = false;
        self.changed(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.fit(self.range_from_utf16(&range_utf16));
        let row = self.last_lines.iter().rposition(|(s, _)| *s <= range.start)?;
        let (start, line) = &self.last_lines[row];
        let top = bounds.top() + self.line_height * row as f32;
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start - start), top),
            point(
                bounds.left() + line.x_for_index((range.end - start).min(line.len())),
                top + self.line_height,
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let index = self.index_for_mouse_position(point);
        Some(self.offset_to_utf16(index))
    }
}

/// The painted text of a [`TextInput`].
struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    /// The text's bounds: the element's, moved left in a single-line field
    /// whose cursor is past its right edge.
    bounds: Bounds<Pixels>,
    lines: Vec<(usize, ShapedLine)>,
    ghost: Option<(Point<Pixels>, ShapedLine)>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// The editor's colors for `text`: each lexer span's byte range and the
/// color it is drawn in.
pub fn code_colors(text: &str, theme: &Theme) -> Vec<(Range<usize>, Hsla)> {
    lex_document(text)
        .into_iter()
        .filter(|s| s.kind != SpanKind::Whitespace)
        .map(|s| (s.start..s.end, theme.span(s.kind)))
        .collect()
}

/// The color runs of one line of the editor: one run per lexer span.
fn code_runs(text: &str, line_range: Range<usize>, spans: &[(Range<usize>, SpanKind)], base: &TextRun, theme: &Theme) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut at = line_range.start;
    for (r, kind) in spans {
        if r.end <= line_range.start || r.start >= line_range.end {
            continue;
        }
        let s = r.start.max(line_range.start);
        let e = r.end.min(line_range.end);
        if s > at {
            runs.push(TextRun { len: s - at, ..base.clone() });
        }
        let color = theme.span(*kind);
        runs.push(TextRun {
            len: e - s,
            color,
            underline: (*kind == SpanKind::Unknown).then_some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.),
                wavy: false,
            }),
            ..base.clone()
        });
        at = e;
    }
    if at < line_range.end {
        runs.push(TextRun { len: line_range.end - at, ..base.clone() });
    }
    let _ = text;
    runs
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let lines = if input.code {
            input.content.matches('\n').count() + 1
        } else {
            1
        };
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (window.line_height() * lines as f32 + input.tail_room).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = cx.global::<Theme>().clone();
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let base = TextRun {
            len: 0,
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let mut lines = Vec::new();
        if content.is_empty() {
            let shown: SharedString = input.placeholder.clone();
            let run = TextRun { len: shown.len(), color: theme.weak, ..base.clone() };
            let runs = if shown.is_empty() { vec![] } else { vec![run] };
            lines.push((0, window.text_system().shape_line(shown, font_size, &runs, None)));
        } else {
            let spans: Vec<(Range<usize>, SpanKind)> = if input.code {
                lex_document(&content).into_iter().map(|s| (s.start..s.end, s.kind)).collect()
            } else {
                Vec::new()
            };
            let mut start = 0;
            for text in content.split('\n') {
                let range = start..start + text.len();
                let mut runs = if input.code {
                    code_runs(&content, range.clone(), &spans, &base, &theme)
                } else {
                    vec![TextRun { len: text.len(), ..base.clone() }]
                };
                if let Some(m) = input.marked_range.as_ref().filter(|m| m.start >= range.start && m.end <= range.end) {
                    runs = mark(runs, m.start - range.start..m.end - range.start);
                }
                runs.retain(|r| r.len > 0);
                let line = window
                    .text_system()
                    .shape_line(SharedString::from(text.to_string()), font_size, &runs, None);
                lines.push((start, line));
                start = range.end + 1;
            }
        }
        let row_of = |at: usize| -> usize {
            lines.iter().rposition(|(s, _)| *s <= at).unwrap_or(0)
        };
        let mut bounds = bounds;
        if !input.code && input.focus_handle.is_focused(window) {
            let (s, line) = &lines[0];
            let x = if content.is_empty() { px(0.) } else { line.x_for_index(cursor - s) };
            bounds.origin.x -= (x + px(2.) - bounds.size.width).max(px(0.));
        }
        let pos_of = |at: usize| -> Point<Pixels> {
            let row = row_of(at);
            let (s, line) = &lines[row];
            let x = if content.is_empty() { px(0.) } else { line.x_for_index(at - s) };
            point(bounds.left() + x, bounds.top() + line_height * row as f32)
        };
        let mut selections = Vec::new();
        let cursor_quad = if selected_range.is_empty() {
            let p = pos_of(cursor);
            Some(fill(Bounds::new(p, size(px(2.), line_height)), theme.accent))
        } else {
            let (a, b) = (row_of(selected_range.start), row_of(selected_range.end));
            for (row, (s, line)) in lines.iter().enumerate().take(b + 1).skip(a) {
                let from = if row == a { line.x_for_index(selected_range.start - s) } else { px(0.) };
                let to = if row == b {
                    line.x_for_index(selected_range.end - s)
                } else {
                    line.width + px(6.)
                };
                let top = bounds.top() + line_height * row as f32;
                selections.push(fill(
                    Bounds::from_corners(point(bounds.left() + from, top), point(bounds.left() + to, top + line_height)),
                    theme.selection,
                ));
            }
            None
        };
        let ghost = input.ghost.clone().filter(|_| selected_range.is_empty()).map(|g| {
            let run = TextRun { len: g.len(), color: theme.weak, ..base.clone() };
            (pos_of(cursor), window.text_system().shape_line(g.into(), font_size, &[run], None))
        });
        PrepaintState { bounds, lines, ghost, cursor: cursor_quad, selections }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let bounds = prepaint.bounds;
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        for q in prepaint.selections.drain(..) {
            window.paint_quad(q);
        }
        let line_height = window.line_height();
        for (row, (_, line)) in prepaint.lines.iter().enumerate() {
            let origin = point(bounds.left(), bounds.top() + line_height * row as f32);
            line.paint(origin, line_height, window, cx).ok();
        }
        let focused = focus_handle.is_focused(window);
        if focused {
            if let Some((at, ghost)) = prepaint.ghost.take() {
                ghost.paint(at, line_height, window, cx).ok();
            }
            if let Some(cursor) = prepaint.cursor.take() {
                window.paint_quad(cursor);
            }
        }
        let lines = std::mem::take(&mut prepaint.lines);
        let content_empty = self.input.read(cx).content.is_empty();
        self.input.update(cx, |input, _cx| {
            input.last_lines = if content_empty { vec![(0, lines[0].1.clone())] } else { lines };
            input.last_bounds = Some(bounds);
            input.line_height = line_height;
        });
    }
}

/// The columns `line` takes in a monospace font; a non-ASCII character may
/// take two.
fn columns(line: &str) -> usize {
    line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// The width of one column of the editor.
pub fn advance(theme: &Theme, window: &Window) -> Pixels {
    let text = window.text_system();
    let font = text.resolve_font(&gpui::font(theme.mono.clone()));
    text.ch_advance(font, px(13.)).unwrap_or(px(8.))
}

/// Underlines byte range `marked` of a line's runs (IME composition).
fn mark(runs: Vec<TextRun>, marked: Range<usize>) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0;
    for run in runs {
        let (s, e) = (at, at + run.len);
        at = e;
        let cut = |a: usize, b: usize, underline: bool| TextRun {
            len: b.saturating_sub(a),
            underline: if underline {
                Some(UnderlineStyle { color: Some(run.color), thickness: px(1.), wavy: false })
            } else {
                run.underline
            },
            ..run.clone()
        };
        let ms = marked.start.clamp(s, e);
        let me = marked.end.clamp(s, e);
        out.push(cut(s, ms, false));
        out.push(cut(ms, me, true));
        out.push(cut(me, e, false));
    }
    out
}

/// The hue-saturation-lightness of a `0xRRGGBB` color.
pub fn hex(rgb: u32) -> Hsla {
    gpui::rgb(rgb).into()
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let context = if self.code { "TextInput code" } else { CONTEXT };
        let field = div()
            .key_context(context)
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::document_start))
            .on_action(cx.listener(Self::document_end))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::delete_word))
            .on_action(cx.listener(Self::delete_to_line_start))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::back_tab))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::space))
            .on_action(cx.listener(Self::ctrl_space))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move));
        if self.code {
            // As wide as the longest line, so the editor scrolls sideways.
            let columns = self.content.lines().map(columns).max().unwrap_or(0);
            field
                .min_w_full()
                .w(advance(&theme, _window) * (columns + 4) as f32)
                .font_family(theme.mono.clone())
                .text_size(px(13.))
                .line_height(px(18.))
                .px(px(4.))
                .py(px(2.))
                .child(TextElement { input: cx.entity() })
        } else {
            let focused = self.focus_handle.is_focused(_window);
            field
                .w_full()
                .px(px(4.))
                .py(px(2.))
                .rounded(px(3.))
                .border_1()
                .border_color(if focused { theme.accent } else { theme.border })
                .bg(if self.enabled { theme.field } else { theme.panel })
                .text_color(if self.enabled { theme.text } else { theme.weak })
                .text_size(px(13.))
                .line_height(px(18.))
                .overflow_hidden()
                .child(TextElement { input: cx.entity() })
        }
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
