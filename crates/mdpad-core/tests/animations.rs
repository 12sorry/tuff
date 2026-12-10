//! Deterministic animation checks.
//!
//! The GPUI test clock is driven explicitly, so "no intermediate frame" is a
//! property we can assert instead of a thing to eyeball. Each ambient kind is
//! rendered through the real `layout_spec::animate` path; with
//! `transition_ms = 0` the element must already sit in its resting state on the
//! first frame and must schedule no follow-up work. A companion case with a
//! real `transition_ms` proves the assertions are not vacuous.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, px, size, AnyWindowHandle, AppContext, Context, InteractiveElement, Render, Styled,
    TestAppContext, VisualTestContext, Window,
};
use gpui_kit::component::theme::Theme;
use mdpad_core::layout_spec::{animate, child_clip, transition_animates, ChildClip, Node, Style};

const KINDS: &[&str] = &[
    "pulse",
    "blink",
    "scan",
    "fade",
    "slide",
    "slide_right",
    "slide_up",
    "slide_down",
];

struct AnimView {
    kind: &'static str,
    transition_ms: f32,
    renders: Rc<Cell<usize>>,
}

impl Render for AnimView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        self.renders.set(self.renders.get() + 1);
        let colors = Theme::global(cx).colors;
        let style = Style {
            animate: Some(self.kind.to_owned()),
            animate_speed: Some(0.5),
            animate_amount: Some(0.4),
            ..Style::default()
        };
        animate(
            div()
                .w(px(120.0))
                .h(px(20.0))
                .debug_selector(|| "anim-target".to_owned()),
            self.kind,
            &style,
            &colors,
            "test",
            self.transition_ms,
        )
    }
}

fn open_anim(
    cx: &mut TestAppContext,
    kind: &'static str,
    transition_ms: f32,
    renders: Rc<Cell<usize>>,
) -> AnyWindowHandle {
    cx.open_window(size(px(200.0), px(60.0)), move |_, _| AnimView {
        kind,
        transition_ms,
        renders,
    })
    .into()
}

fn draw(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .expect("draw a frame");
    cx.run_until_parked();
}

fn target_x(cx: &mut TestAppContext, window: AnyWindowHandle) -> f32 {
    let mut view = VisualTestContext::from_window(window, cx);
    let x = view
        .debug_bounds("anim-target")
        .expect("the animated node was laid out")
        .origin
        .x
        .as_f32();
    drop(view);
    x
}

fn next_frames(cx: &mut TestAppContext, window: AnyWindowHandle) -> usize {
    cx.update_window(window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("simulate a frame")
}

/// `transition_ms < 1` is the single instant-UI gate shared by the layout fade,
/// the layout animations and the WASM widget animations.
#[test]
fn transition_ms_zero_is_the_instant_gate() {
    assert!(!transition_animates(0.0));
    assert!(!transition_animates(0.9));
    assert!(transition_animates(1.0));
    assert!(transition_animates(220.0));
}

/// Structural clipping audit: only slots (`overflow_hidden`) and `scroll`
/// containers (`overflow_y_scrollbar`) clip their children. A rounded node
/// with a glow or a gradient is deliberately *not* in that set — its glow is a
/// shadow painted outside the box and its gradient is only its own background.
#[test]
fn glow_and_gradient_nodes_do_not_clip_their_children() {
    fn node(kind: &str, style: Style) -> Node {
        Node {
            kind: kind.to_owned(),
            style,
            children: Vec::new(),
            text: None,
            slot: None,
            src: None,
        }
    }
    let styled = node(
        "column",
        Style {
            radius: Some(4.0),
            glow: Some("#112233".to_owned()),
            gradient: Some(vec!["#010203".to_owned(), "#040506".to_owned()]),
            ..Style::default()
        },
    );
    assert_eq!(child_clip(&styled), ChildClip::None);
    assert_eq!(
        child_clip(&node("slot", Style::default())),
        ChildClip::Hidden
    );
    assert_eq!(
        child_clip(&node("scroll", Style::default())),
        ChildClip::ScrollY
    );
    for kind in ["row", "grid", "absolute", "text", "image", "divider"] {
        assert_eq!(
            child_clip(&node(kind, Style::default())),
            ChildClip::None,
            "{kind}"
        );
    }
}

/// With `transition_ms = 0` no animation kind schedules a follow-up frame or a
/// timer-driven re-render, and the earlier frame is already the resting state.
#[gpui::test]
fn every_animation_kind_is_instant_at_transition_ms_zero(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for kind in KINDS {
        let renders = Rc::new(Cell::new(0));
        let window = open_anim(cx, kind, 0.0, renders.clone());
        draw(cx, window);
        let painted = renders.get();
        assert!(painted >= 1, "{kind} never rendered");

        assert_eq!(next_frames(cx, window), 0, "{kind} requested a frame");

        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(
            renders.get(),
            painted,
            "{kind} re-rendered after the clock advanced"
        );
    }
}

/// The non-vacuous counterpart: with a real `transition_ms` the same kinds do
/// animate, so a regression that starts ignoring the setting is caught.
#[gpui::test]
fn a_real_transition_still_animates(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    // Oneshot kinds drive GPUI animation frames.
    for kind in ["fade", "slide", "slide_right", "slide_up", "slide_down"] {
        let window = open_anim(cx, kind, 220.0, Rc::new(Cell::new(0)));
        draw(cx, window);
        assert!(
            next_frames(cx, window) > 0,
            "{kind} did not schedule a frame with a real transition"
        );
    }
    // Repeating kinds are throttled by a timer, so advancing the clock must
    // produce an extra render.
    for kind in ["pulse", "blink", "scan"] {
        let renders = Rc::new(Cell::new(0));
        let window = open_anim(cx, kind, 220.0, renders.clone());
        draw(cx, window);
        let painted = renders.get();
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        assert!(
            renders.get() > painted,
            "{kind} did not re-render with a real transition"
        );
    }
}

/// The geometry proof of "no intermediate frame": a `slide` is already at its
/// final x on the first painted frame and does not move when the clock runs.
/// The same scene with `transition_ms = 220` starts offset and only arrives
/// there afterwards — otherwise this assertion would prove nothing.
#[gpui::test]
fn slide_at_transition_ms_zero_is_final_on_the_first_frame(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let instant = open_anim(cx, "slide", 0.0, Rc::new(Cell::new(0)));
    draw(cx, instant);
    let first = target_x(cx, instant);
    cx.executor().advance_clock(Duration::from_secs(2));
    draw(cx, instant);
    let later = target_x(cx, instant);
    assert_eq!(
        first, later,
        "an instant slide moved after the clock advanced"
    );

    let animated = open_anim(cx, "slide", 220.0, Rc::new(Cell::new(0)));
    draw(cx, animated);
    let start = target_x(cx, animated);
    assert!(
        (start - later).abs() > 10.0,
        "the animated slide started at its final position (start {start}, final {later})"
    );
    cx.executor().advance_clock(Duration::from_secs(2));
    draw(cx, animated);
    assert_eq!(
        target_x(cx, animated),
        later,
        "the animated slide never settled"
    );
}
