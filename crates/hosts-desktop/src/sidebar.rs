use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

#[derive(Clone)]
pub(crate) struct DraggedSet {
    pub id: String,
    pub name: SharedString,
}

impl Render for DraggedSet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .bg(cx.theme().accent)
            .text_color(cx.theme().accent_foreground)
            .child(self.name.clone())
    }
}
