//! Kit's diff viewer, drawn again when its size or its state changes.
//!
//! Kit's `Diff` learns its width as it is laid out, and asks for another
//! frame with a notify. That one is lost, as GPUI schedules nothing for a
//! notify made while it draws. A later one, as when the syntax is
//! highlighted, is lost too: the panes that hold the viewer are cached, and
//! GPUI draws a cached view again only for its own notify, not for that of a
//! state it shows. Nothing need draw the pane again soon in a browser, so
//! there the diff stayed blank.
//!
//! Still so in GPUI Kit 1.1.0. Once its `Diff` redraws by itself, use it
//! bare.

use gpui_kit::component::{
    diff::{Diff, DiffState},
    ElementExt as _,
};
use gpui_kit::{
    div, App, Entity, IntoElement, ParentElement as _, Pixels, RenderOnce, Size, Styled as _,
    Subscription, Window,
};

/// `diff`, which shows `state`, in all of its parent's room.
#[derive(IntoElement)]
pub(crate) struct LiveDiff {
    state: Entity<DiffState>,
    diff: Diff,
}

/// What a [`LiveDiff`] keeps between frames. Its notify draws the view the
/// diff is in.
struct Drawn {
    size: Size<Pixels>,
    _changes: Subscription,
}

impl LiveDiff {
    pub(crate) fn new(state: &Entity<DiffState>, diff: Diff) -> Self {
        Self {
            state: state.clone(),
            diff,
        }
    }
}

impl RenderOnce for LiveDiff {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { state, diff } = self;
        let drawn = window.use_keyed_state(("live-diff", state.entity_id()), cx, |_, cx| Drawn {
            size: Size::default(),
            _changes: cx.observe(&state, |_, _, cx| cx.notify()),
        });
        div()
            .size_full()
            .child(diff)
            .on_prepaint(move |bounds, window, cx| {
                let resized = drawn.update(cx, |drawn, _| {
                    std::mem::replace(&mut drawn.size, bounds.size) != bounds.size
                });
                if resized {
                    // Twice: the first frame lays the rows out at the new
                    // width, and the second has the heights Kit restores
                    // after that, which the scrollbar needs.
                    window.on_next_frame(move |window, cx| {
                        drawn.update(cx, |_, cx| cx.notify());
                        window.on_next_frame(move |_, cx| drawn.update(cx, |_, cx| cx.notify()));
                    });
                }
            })
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "the test compares laid-out widths, in pixels"
)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui_kit::component::diff::DiffFile;
    use gpui_kit::{
        px, size, AnyView, AppContext as _, Context, Render, StyleRefinement, TestAppContext,
        TestDispatcher, VisualTestContext,
    };

    use super::*;

    /// The diff, in a cached pane as the app's are.
    struct Pane {
        state: Entity<DiffState>,
        header: Rc<Cell<Pixels>>,
        draws: Rc<Cell<usize>>,
    }

    impl Render for Pane {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            self.draws.set(self.draws.get() + 1);
            let header = Rc::clone(&self.header);
            let diff = Diff::new(&self.state)
                .soft_wrap(true)
                .render_header(move |_, _, _| {
                    let header = Rc::clone(&header);
                    div()
                        .w_full()
                        .child("a.txt")
                        .on_prepaint(move |bounds, _, _| header.set(bounds.size.width))
                })
                .size_full();
            LiveDiff::new(&self.state, diff)
        }
    }

    struct Holder(Entity<Pane>);

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            let pane = self.0.clone();
            div()
                .size_full()
                .child(AnyView::from(pane).cached(StyleRefinement::default().size_full()))
        }
    }

    /// A new diff fills its pane, follows the window's width, draws again
    /// for a change in its state, and rests in between: nothing else redraws
    /// it here, as nothing does in a browser. The headless UI tests can't
    /// tell, as they draw everything at each step.
    #[test]
    fn a_diff_in_a_cached_pane_draws_itself() {
        let text_system = crate::ui_tests::text_system();
        let mut cx =
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        cx.update(gpui_kit::init);
        let patch = "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+two\n";
        let files = DiffFile::parse(patch).expect("a patch");
        let state = cx.update(|cx| cx.new(|cx| DiffState::new(files, cx)));
        let (header, draws) = (Rc::<Cell<Pixels>>::default(), Rc::<Cell<usize>>::default());
        let pane = cx.update(|cx| {
            cx.new(|_| Pane {
                state: state.clone(),
                header: Rc::clone(&header),
                draws: Rc::clone(&draws),
            })
        });
        let (_, cx) = cx.add_window_view(|_, _| Holder(pane));
        // The frames a platform would deliver for as long as any are asked
        // for, up to more than it should take.
        let settle = |cx: &mut VisualTestContext| {
            for _ in 0..10 {
                cx.run_until_parked();
                if cx.update(|window, cx| window.simulate_next_frame(cx)) == 0 {
                    return;
                }
            }
            panic!("the diff keeps asking for frames");
        };
        settle(cx);
        assert!(header.get() > px(100.), "drawn {:?} wide", header.get());

        // A resize draws once by itself, with the rows still as they were.
        let (width, before) = (header.get(), draws.get());
        let window = cx.update(|window, _| window.viewport_size());
        cx.simulate_resize(size(window.width + px(100.), window.height));
        settle(cx);
        assert_eq!(header.get(), width + px(100.), "it follows the width");
        assert!(draws.get() >= before + 3, "two frames after the resize's");

        let before = draws.get();
        settle(cx);
        assert_eq!(draws.get(), before, "it rests");
        state.update(cx, |_, cx| cx.notify());
        settle(cx);
        assert!(draws.get() > before, "its state's change draws it");
    }
}
