use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse;
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::{event, Element, Event, Length, Point, Rectangle, Size, Theme, Vector};

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Smooth single-view directional entrance glide without double-layout or nested clip leaks.
pub struct SlideTransition<'a, Message> {
    curr: Element<'a, Message>,
    progress: f32,
    direction: f32,
    max_slide_px: f32,
}

impl<'a, Message> SlideTransition<'a, Message> {
    pub fn new(
        curr: impl Into<Element<'a, Message>>,
        progress: f32,
        direction: f32,
        max_slide_px: f32,
    ) -> Self {
        Self {
            curr: curr.into(),
            progress: progress.clamp(0.0, 1.0),
            direction,
            max_slide_px,
        }
    }

    fn is_active(&self) -> bool {
        self.progress < 1.0
    }

    fn offset_x(&self) -> f32 {
        if !self.is_active() {
            return 0.0;
        }
        let eased = ease_out_cubic(self.progress);
        self.direction * self.max_slide_px * (1.0 - eased)
    }
}

impl<'a, Message> Widget<Message, Theme, iced::Renderer> for SlideTransition<'a, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.curr)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.curr));
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let curr_node = self
            .curr
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits);
        let size = limits.resolve(Length::Fill, Length::Fill, curr_node.size());
        layout::Node::with_children(size, vec![curr_node])
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(curr_layout) = layout.children().next() {
            self.curr
                .as_widget()
                .operate(&mut tree.children[0], curr_layout, renderer, operation);
        }
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) -> event::Status {
        let Some(curr_layout) = layout.children().next() else {
            return event::Status::Ignored;
        };

        let dx = self.offset_x();
        let translated_cursor = if dx.abs() > f32::EPSILON {
            match cursor {
                mouse::Cursor::Available(p) => {
                    mouse::Cursor::Available(Point::new(p.x - dx, p.y))
                }
                other => other,
            }
        } else {
            cursor
        };

        self.curr.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            curr_layout,
            translated_cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        )
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let Some(curr_layout) = layout.children().next() else {
            return mouse::Interaction::None;
        };

        let dx = self.offset_x();
        let translated_cursor = if dx.abs() > f32::EPSILON {
            match cursor {
                mouse::Cursor::Available(p) => {
                    mouse::Cursor::Available(Point::new(p.x - dx, p.y))
                }
                other => other,
            }
        } else {
            cursor
        };

        self.curr.as_widget().mouse_interaction(
            &tree.children[0],
            curr_layout,
            translated_cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let Some(curr_layout) = layout.children().next() else {
            return;
        };

        let dx = self.offset_x();
        if dx.abs() <= f32::EPSILON {
            self.curr.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                curr_layout,
                cursor,
                viewport,
            );
            return;
        }

        use iced::advanced::Renderer as _;
        let curr_viewport = Rectangle {
            x: viewport.x - dx,
            ..*viewport
        };
        renderer.with_translation(Vector::new(dx, 0.0), |renderer| {
            self.curr.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                curr_layout,
                cursor,
                &curr_viewport,
            );
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let curr_layout = layout.children().next()?;
        let dx = self.offset_x();
        self.curr.as_widget_mut().overlay(
            &mut tree.children[0],
            curr_layout,
            renderer,
            translation + Vector::new(dx, 0.0),
        )
    }
}

impl<'a, Message: 'a> From<SlideTransition<'a, Message>> for Element<'a, Message> {
    fn from(widget: SlideTransition<'a, Message>) -> Self {
        Self::new(widget)
    }
}
