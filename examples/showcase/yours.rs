//! Make it yours: the theme, the brand color, and the terminal it is seen on.

use termui::input::Input;
use termui::layout::Block;
use termui::theme::{Background, Rgb, Theme};
use termui::widgets::Handled;
use termui::widgets::band::Band;
use termui::widgets::form::{Form, FormAction};

use super::look::Look;
use super::{READABLE, View, example};

pub(crate) struct Yours {
    form: Form,
}

fn a_color(text: &str) -> Result<(), String> {
    match Rgb::parse_hex(text) {
        Some(_) => Ok(()),
        None => Err("Six hex digits, such as #ff7a45".into()),
    }
}

impl Yours {
    pub(crate) fn new(look: &Look) -> Self {
        let form = Form::new()
            .pick_one("theme", "Theme", Look::THEMES.map(|(name, ..)| name))
            .pick_one(
                "brand",
                "Your brand color",
                Look::BRANDS.map(|(name, _)| name),
            )
            .text_field("hex", "Or type it")
            .placeholder("#6c9eff")
            .valid(a_color)
            .pick_one("background", "Background", ["dark", "light"])
            .pick_one(
                "depth",
                "Colors",
                look.depths().iter().map(|(name, _)| *name),
            )
            .submit("Show my theme file");
        let mut yours = Self { form };
        yours.follow(look);
        yours
    }

    /// Show what `look` is set to.
    pub(crate) fn follow(&mut self, look: &Look) {
        self.form.set_picked("theme", Some(look.theme));
        self.form.set_picked("brand", look.brand_index());
        self.form.set_picked("depth", Some(look.depth_index()));
        let light = look.colors.background == Background::Light;
        self.form.set_picked("background", Some(light.into()));
        // Leave a color that is half typed alone.
        let typed = Rgb::parse_hex(self.form.text("hex"));
        let typing = self.form.focused() == "hex" && typed.is_none();
        if !typing && typed != Some(look.brand) {
            self.form.set_text("hex", &look.brand.to_string());
        }
    }

    /// Handle a key, a paste, or a click, and set `look` to match. True asks to
    /// see the theme file.
    pub(crate) fn input(&mut self, input: &Input, look: &mut Look) -> bool {
        let handled = match input {
            // A pasted color replaces the one that is there.
            Input::Paste(text) if self.form.focused() == "hex" => {
                self.form.set_text("hex", text.trim());
                Handled::Action(FormAction::Changed("hex"))
            }
            input => self.form.handle_input(input),
        };
        match handled {
            Handled::Action(FormAction::Submitted) => return true,
            Handled::Action(FormAction::Changed(field)) => self.apply(field, look),
            Handled::Consumed | Handled::Ignored => {}
        }
        false
    }

    fn apply(&mut self, field: &str, look: &mut Look) {
        let picked = |form: &Form| form.picked(field);
        match field {
            "theme" => look.theme = picked(&self.form),
            "brand" => look.brand = Look::BRANDS[picked(&self.form)].1,
            "background" => {
                look.colors.background = [Background::Dark, Background::Light][picked(&self.form)];
            }
            "depth" => look.colors.depth = look.depths()[picked(&self.form)].1,
            _ => match Rgb::parse_hex(self.form.text("hex")) {
                Some(brand) => look.brand = brand,
                None => {
                    let error = a_color(self.form.text("hex")).unwrap_err();
                    self.form.set_error("hex", error);
                }
            },
        }
    }

    pub(crate) fn view(&self, theme: &Theme, look: &Look, width: u16) -> View {
        let wide = width >= 110;
        let form = |cells| self.form.render(theme, cells);
        let body = if wide {
            Block::row([form(52), example(theme, width - 56)], 4)
        } else {
            form(width.min(READABLE))
        };
        let mut keys = self.form.keys();
        keys.push(("esc", "back"));
        View {
            band: Band::new("termui-kit yours").meta(look.brand.to_string()),
            body,
            keys,
        }
    }
}
