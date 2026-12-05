# Design

Plume's interface follows one idea, "the notebook under glass": the system's glass for what you navigate with,
a notebook page for what you read. This page says what that means in practice, so that a change keeps the
interface Plume's own rather than a template. The values live in `ui/src/styles/tokens.css`.

## Rules

- **Glass is for function, not content.** The sidebar and the dictation pill sit on the system's glass (on macOS;
  elsewhere they paint a surface barely different from the page). Nothing that is read sits on glass.
- **No cards around lists.** A section is a title, a hairline, rows separated by hairlines. A list of dictations
  has no lines at all, only space.
- **A reading column.** Content sits in a centred column of 640 px. The text you dictated (15 px) is larger than
  the interface (13 px). Five text sizes in all: 22, 15, 13, 12, 11. Hierarchy comes from weight and grey.
- **Paper and ink.** Surfaces are almost neutral, barely warm, and neighbouring surfaces differ by a few levels
  out of 255. No gradients, no purple.
- **Saffron means alive.** The saffron dot of the logo marks what is live: ready, listening, done, a switch that
  is on. It never colours a button or a title. As text on paper it is darkened to stay readable.
- **Bodoni is the signature.** Bodoni Moda italic is used for the wordmark and the headline of the home page.
  Everything else is the system font.
- **Hover is immediate and barely visible, press is felt.** Hover is a 4 % veil with no transition; a press
  scales to 0.97 in 120 ms. Nothing moves around (see Motion).
- **Every action answers.** A button that does something says so ("Copied", "Added"); every removal can be undone
  for six seconds.

## Motion

What moves, and what does not, follows how often it is seen.

- **A change of page does not animate.** It happens dozens of times a day: the new page is there on the next frame.
  What makes that true is speed, not a transition: a click must be painted within 100 ms, the limit under which an answer feels
  immediate, whatever the size of the history (`npm --prefix ui run probe` measures it with 1 200 dictations; the history only mounts the dictations
  near the screen).
- **A press is always seen.** Buttons scale to 0.97 in 120 ms and come back in 200 ms. A tap on a trackpad is over
  in one frame, so the press is held for at least 110 ms (`ui/src/lib/press.ts`). Keyboard actions do not animate.
- **A confirmation is drawn.** On "Copy", the icon shrinks and blurs out in 140 ms and a check springs in behind
  it while its stroke draws itself; the label crosses to "Copied" through a slight blur; the width never changes.
  It shows at the click, not when the app answers.
- **What arrives is slower than what leaves.** The message at the bottom rises 6 px out of a blur in 260 ms and
  leaves in 140 ms.
- **Transitions, not keyframes,** for anything a second click can interrupt; only `transform`, `opacity` and
  `filter` move. With "reduce motion" on, states change without movement.
- **Same on both engines.** `npm --prefix ui run motion` photographs each animation frame by frame in WebKit (the
  Mac's engine) and Chromium (Windows's), side by side.

## The pill

One shape that changes size from one state to the next instead of disappearing and reappearing: a line at rest,
which opens under the mouse; a wave and a full saffron dot while listening; a ring while writing; a timer after
thirty seconds; messages on two lines at most. The change of shape is a spring without bounce that can be
interrupted at any moment. The pill is always dark, whatever the theme.

It never takes the keyboard focus: its window lets the mouse through, and its clicks and hover are read by the
same listener that hears the dictation key. On macOS the glass under it is drawn by the system, on a light layer
of ink (42 %) that keeps the glass dark on a white page.

## Where it comes from

The direction was chosen after measuring nine apps on real screenshots: Wispr Flow and Superwhisper (same job),
Granola, Things 3, Craft, Raycast, Linear, Arc, and the macOS 26 Settings app. What they share, more than any
individual style: surfaces that are almost equal, very few text sizes, colour in small touches, a centred reading
column, the user's text larger than the interface, a hairline or nothing between rows, a grey fill for selection,
an immediate hover and a visible press.

| In Plume | Comes from |
|---|---|
| Floating glass sidebar | macOS 26 Settings |
| Settings and Diagnostics pinned at the bottom, theme toggle in the sidebar | Wispr Flow, Granola, Arc |
| Group titles in the sidebar | Wispr Flow, Granola, Linear |
| Centred 640 px column | Linear, Granola |
| Dictated text larger than the interface | Granola |
| No card around a list, a hairline under a section title | Things 3 |
| Grey fill for the selected row | Raycast, Linear, Craft |
| Colour in small touches | Things 3, Raycast, Superwhisper |
| Immediate hover, press at 0.97 | Linear |
| A pill without bounce | Wispr Flow |
| The three tones shown on the same sentence | Wispr Flow |

What is Plume's own: Bodoni italic for the wordmark, the saffron dot that means "alive", the feather of the logo
(two circles through each other's centre, eleven barbs as sound bars), and the margin of the notebook where the
time of each dictation is written.
