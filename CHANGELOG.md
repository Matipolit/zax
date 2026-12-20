# Changelog

## 0.2.0 (2026-12-20)

What Kapelle's window drawn with zax needed, done in zax.

Breaking:

- `for_rows` makes a row's view when it first comes near the view: until
  then a far row has a placeholder and no nodes of its own (its text isn't
  found). A few rows inserted near the view are made at once; Ctrl+A in a
  selection group makes the rest first.
- The drag-and-drop move handler is `drop_drag_move` (the pointer's drag is
  `on_drag`).
- `Driver::update` runs as many passes as rows coming near the view need.

New:

- Pictures: `image(ImageData)` with `Fit` (contain, cover, fill, zoom),
  mipmapped textures in a cache; gradient backgrounds.
- Pointer: right, middle and other buttons; context menus at the pointer
  (a field's own: undo, cut, copy, paste); `on_drag`; `on_wheel`; Ctrl,
  Shift and Alt with the wheel; Plasma's wheel step; more cursor shapes.
- Wayland: files, links and text dropped on a view; the primary selection
  (middle-click paste); the window's title, full screen and maximized;
  screenshots.
- Editing: undo and redo; Insert-key shortcuts; `FieldControl`; Tab focus
  with a ring; the caret's blink at Plasma's rate, resting after 10 s;
  suggestions with hints, uncapped, in a scrolling popup.
- Content: `ScrollControl::to_row` and `to_view`; Markdown italic, colour,
  dimmed and its streaming end mark; smaller code blocks; middle elision;
  spinners on one clock; reduced motion; tracked scrollbars; `empty()`.
- `Rows::move_row`: a row moved keeps its view.
- 43 more Lucide icons.
- `ZAX_STATS` says how long each step of starting took.

Faster (measured in Kapelle, PERF_LEDGER.md section 24):

- Disposing many siblings, and effects reading a widely read signal, no
  longer cost O(n²).
- Fonts load on a thread while the window connects and the GPU starts;
  fallback fonts for symbols and emoji are found once the window shows.

## 0.1.0

The first version: reactive views, Taffy layout, a Vulkan renderer,
Wayland windows and popups, text with parley, and the basic and chat
components.
