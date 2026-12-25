//! The current song's lyrics: timed ones light up line by line and scroll
//! along, and clicking a line plays the song from there.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rugkit::prelude::*;
use rugkit::{ListScroll, VirtualList};

use super::parts::painted;
use super::Ctx;
use crate::state::{Lyrics, Signals, COVER_WIDTH};

/// rugkit's lists have rows of one height, but lyric lines wrap. So each line
/// covers as many of these thin rows as it needs.
const STEP: f64 = 8.0;
const SIDE: f64 = 24.0;
const WIDTH: f64 = COVER_WIDTH - 2.0 * SIDE;
/// Where in the pane the current line rests, from the top.
const REST: f64 = 0.38;
/// Don't follow the song for this long after someone scrolled by hand.
const HANDS_OFF: Duration = Duration::from_secs(4);

/// Where each line is, in steps from the top.
#[derive(Default)]
struct Layout {
    lyrics: Rc<Lyrics>,
    /// First step of every line, the source, and the end.
    tops: Vec<usize>,
}

impl Layout {
    fn new(p: &mut Painter<'_>, lyrics: Rc<Lyrics>) -> Self {
        let (words, source) = (words(1.0), source());
        let gap = if lyrics.times.is_empty() { 4.0 } else { 14.0 };
        // Room above the first line, as there is at the sides.
        let mut at = (SIDE / STEP) as usize;
        let mut tops = Vec::with_capacity(lyrics.lines.len() + 2);
        let mut add = |height: f64| {
            tops.push(at);
            at += (height / STEP).ceil() as usize;
        };
        for line in &lyrics.lines {
            let line = if line.is_empty() { " " } else { line };
            add(p.measure_text(line, Some(WIDTH), &words).height + gap);
        }
        add(p.measure_text(&lyrics.source, Some(WIDTH), &source).height + SIDE);
        tops.push(at);
        Self { lyrics, tops }
    }

    fn steps(&self) -> usize {
        self.tops.last().copied().unwrap_or(0)
    }

    /// The line (or the source, after the last one) that covers `step`.
    fn line_at(&self, step: usize) -> Option<usize> {
        self.tops.partition_point(|top| *top <= step).checked_sub(1)
    }
}

fn words(alpha: f32) -> TextStyle {
    painted(20.0, Color::WHITE.with_alpha(alpha)).weight(FontWeight::SEMIBOLD)
}

fn source() -> TextStyle {
    painted(12.0, Color::WHITE.with_alpha(0.6))
}

/// Scrolls the lyrics along with the song, in one step per line: each frame
/// redraws the whole window, so gliding would cost several times the CPU and
/// 40 MB more.
pub struct Follow {
    scroll: ListScroll,
    layout: Signal<Rc<Layout>>,
    height: Cell<f64>,
    /// The line it scrolled to last.
    line: Cell<Option<usize>>,
    /// The offset it set last; any other one was set by hand.
    set: Cell<f64>,
    hands_off_until: Cell<Option<Instant>>,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            scroll: ListScroll::new(),
            layout: signal(Rc::default()),
            height: Cell::default(),
            line: Cell::default(),
            set: Cell::default(),
            hands_off_until: Cell::default(),
        }
    }
}

impl Follow {
    /// Measure new lyrics, which takes a painter. Call before drawing.
    pub fn lay_out(&self, p: &mut Painter<'_>, s: &Signals) {
        let lyrics = s.lyrics.get_untracked();
        let known = self
            .layout
            .with_untracked(|layout| Rc::ptr_eq(&layout.lyrics, &lyrics));
        if known || !s.lyrics_on.get_untracked() {
            return;
        }
        self.layout.set(Rc::new(Layout::new(p, lyrics)));
        self.scroll_to(0.0);
        self.restart();
        self.update(s);
    }

    /// Call whenever the line may have changed.
    pub fn update(&self, s: &Signals) {
        if !s.lyrics_on.get_untracked() {
            return;
        }
        let now = Instant::now();
        let offset = self.scroll.offset();
        if (offset - self.set.get()).abs() > 0.5 {
            self.set.set(offset);
            self.hands_off_until.set(Some(now + HANDS_OFF));
        }
        let line = s.lyrics_line.get_untracked();
        if self.line.replace(line) == line
            || self.hands_off_until.get().is_some_and(|until| now < until)
        {
            return;
        }
        let layout = self.layout.get_untracked();
        let ends = line.and_then(|i| Some((layout.tops.get(i)?, layout.tops.get(i + 1)?)));
        if let Some((top, end)) = ends {
            let middle = (top + end) as f64 / 2.0 * STEP;
            self.scroll_to(middle - self.height.get() * REST);
        }
    }

    fn scroll_to(&self, offset: f64) {
        self.scroll.set_offset(offset);
        self.set.set(self.scroll.offset());
    }

    /// Other lyrics, or the same ones from a clicked line on.
    fn restart(&self) {
        self.hands_off_until.set(None);
        self.line.set(None);
    }
}

pub fn lyrics(cx: &Ctx) -> VirtualList {
    let s = cx.s;
    let (now, other, untimed) = (words(1.0), words(0.45), words(0.92));
    let source = source();
    let follow = Rc::clone(&cx.lyrics);
    let layout = follow.layout;
    let count = move || {
        let _ = s.lyrics_line.get();
        let lyrics = s.lyrics.get();
        let steps = |layout: &Rc<Layout>| layout.steps();
        // Lyrics that aren't laid out yet are about to be.
        if lyrics.lines.is_empty() {
            0
        } else {
            layout.with(steps)
        }
    };
    let clicked = Rc::clone(&follow);
    let app = cx.app.clone();
    virtual_list(count, STEP, move |p, step, rect| {
        let layout = layout.get_untracked();
        let lyrics = &layout.lyrics;
        let Some(line) = layout.line_at(step) else {
            return;
        };
        let (text, style) = match lyrics.lines.get(line) {
            Some(text) if lyrics.times.is_empty() => (text, &untimed),
            Some(text) if s.lyrics_line.get_untracked() == Some(line) => (text, &now),
            Some(text) => (text, &other),
            None => (&lyrics.source, &source),
        };
        // Each row shows its slice, as the line's first may be scrolled out.
        let top = rect.y0 - (step - layout.tops[line]) as f64 * STEP;
        p.with_clip(rect, 0.0, |p| {
            p.text_wrapped(text, Point::new(rect.x0 + SIDE, top), WIDTH, style);
        });
    })
    .scroll_position(cx.lyrics.scroll.clone())
    .on_row_click(move |step| {
        let line = clicked.layout.get_untracked().line_at(step);
        if let Some(line) = line {
            clicked.restart();
            app.borrow_mut().play_from_line(line);
        }
    })
    .a11y_label("Lyrics")
    .width(COVER_WIDTH)
    .height({
        let follow = Rc::clone(&cx.lyrics);
        move || {
            let height = super::cover::height(s);
            follow.height.set(height);
            height
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::tests::app;

    fn sheet(timed: bool) -> Rc<Lyrics> {
        Rc::new(Lyrics {
            lines: (0..60)
                .map(|i| "some words that wrap ".repeat(1 + i % 4))
                .collect(),
            times: if timed {
                (0..60).map(|i| i * 2000).collect()
            } else {
                Vec::new()
            },
            source: "Somewhere".into(),
        })
    }

    /// The app showing `lyrics`, and a way to draw a frame.
    fn open(lyrics: Rc<Lyrics>) -> (Ctx, impl FnMut()) {
        let (cx, mut ui) = app();
        cx.app.borrow_mut().preview_playing();
        cx.app.borrow_mut().toggle_lyrics();
        cx.s.lyrics_note.set(String::new());
        cx.s.lyrics.set(lyrics);
        let mut canvas = rugkit::Canvas::new();
        let ctx = cx.clone();
        let draw = move || {
            ctx.lyrics.update(&ctx.s);
            ctx.lyrics.lay_out(&mut canvas.begin_frame(1.0), &ctx.s);
            ui.step(1.0 / 60.0);
        };
        (cx, draw)
    }

    #[test]
    fn the_line_being_sung_moves_to_its_place() {
        let (cx, mut draw) = open(sheet(true));
        draw();
        let follow = Rc::clone(&cx.lyrics);
        assert!(follow.layout.get_untracked().steps() > 60);
        cx.s.lyrics_line.set(Some(30));
        draw();
        let layout = follow.layout.get_untracked();
        let middle = (layout.tops[30] + layout.tops[31]) as f64 / 2.0 * STEP;
        let rest = middle - follow.height.get() * REST;
        assert!((follow.scroll.offset() - rest).abs() < 1.0);
    }

    #[test]
    fn scrolling_by_hand_is_left_alone() {
        let (cx, mut draw) = open(sheet(true));
        draw();
        cx.lyrics.scroll.set_offset(700.0);
        draw();
        cx.s.lyrics_line.set(Some(3));
        draw();
        assert_eq!(cx.lyrics.scroll.offset(), 700.0);
        cx.lyrics.restart(); // a click on a line
        draw();
        assert!(cx.lyrics.scroll.offset() < 700.0);
    }

    #[test]
    fn every_step_belongs_to_its_line() {
        let layout = Layout {
            lyrics: Rc::default(),
            tops: vec![3, 8, 16, 20],
        };
        let lines = [0, 2, 3, 7, 8, 15, 16, 19].map(|step| layout.line_at(step));
        let expected = [
            None,
            None,
            Some(0),
            Some(0),
            Some(1),
            Some(1),
            Some(2),
            Some(2),
        ];
        assert_eq!(lines, expected);
        assert_eq!(layout.steps(), 20);
    }

    #[test]
    fn untimed_lyrics_stay_where_they_are() {
        let (cx, mut draw) = open(sheet(false));
        draw();
        assert!(cx.lyrics.layout.get_untracked().steps() > 60);
        assert_eq!(cx.lyrics.scroll.offset(), 0.0);
    }
}
