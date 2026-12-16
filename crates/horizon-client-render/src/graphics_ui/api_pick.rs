//! The Graphics API row's drop-down list: every renderer this system offers
//! (`GraphicsApi::choices`), with the one in use marked, on the settings shell. A press picks
//! it and goes back to the graphics screen; like the row's own step, it applies at the next
//! start.
use crate::{
    graphics::GraphicsApi,
    lang,
    options_ui::Event,
    settings::Settings,
    settings_shell::{Group, Output, Row, Screen, Sheet, Value},
};

const TITLE: &str = "Graphics API";
const GROUP: &str = "Renderers";
const ABOUT: &str = "The renderer the game draws with. Applies at the next start.";
const CURRENT: &str = "Current";

/// The list; `picked` until the options screen has taken the pick for its Undo.
#[derive(Default)]
pub(crate) struct ApiPickScreen {
    picked: bool,
}

impl ApiPickScreen {
    /// A pick changed the setting since the last call, which the graphics screen's Undo takes
    /// back.
    pub(crate) fn take_picked(&mut self) -> bool {
        std::mem::take(&mut self.picked)
    }
}

/// What a renderer does, under its name in the list.
fn about(api: GraphicsApi) -> &'static str {
    match api {
        GraphicsApi::Auto => "The best renderer this device has, falling back where it fails.",
        GraphicsApi::Vulkan => "Fastest on most GPUs and phones.",
        GraphicsApi::Dx12 => "Windows' own renderer, for drivers whose Vulkan misbehaves.",
        GraphicsApi::OpenGl => "For older GPUs without a working Vulkan driver.",
    }
}

impl Screen for ApiPickScreen {
    type Page = ();
    type Row = GraphicsApi;
    fn title(&self) -> &'static str {
        TITLE
    }
    fn stamp(&self, s: &Settings) -> u64 {
        crate::settings_shell::stamp_of(&s.horizon.api.name())
    }
    fn sheets(&self, s: &Settings) -> Vec<Sheet<(), GraphicsApi>> {
        let rows = GraphicsApi::choices()
            .iter()
            .map(|&api| {
                let value = if api == s.horizon.api {
                    Value::Choice(lang::get(CURRENT))
                } else {
                    Value::Press
                };
                Row::new(api, lang::get(api.label()), value).about(lang::get(about(api)))
            })
            .collect();
        vec![Sheet::new(
            (),
            lang::get(TITLE),
            lang::get(ABOUT),
            vec![Group { name: GROUP, rows }],
        )]
    }
    fn press(&mut self, s: &mut Settings, api: GraphicsApi, _back: bool) -> Vec<Output> {
        super::set_graphics_api(s, api);
        self.picked = true;
        vec![Output::Event(Event::Changed), Output::Done]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list holds this system's renderers, marks the one in use, and a press picks one,
    /// clears a crash fallback and goes back.
    #[test]
    fn picking_a_renderer_sets_it_and_goes_back() {
        let mut s = Settings::default();
        let mut list = ApiPickScreen::default();
        let rows: Vec<_> = list.sheets(&s)[0].groups[0]
            .rows
            .iter()
            .map(|r| (r.id, r.value.clone()))
            .collect();
        assert_eq!(
            rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            GraphicsApi::choices()
        );
        assert_eq!(rows[0].1, Value::Choice("Current".into()));
        assert!(rows[1..].iter().all(|(_, v)| *v == Value::Press));

        let Some(&last) = GraphicsApi::choices().last() else {
            unreachable!()
        };
        s.horizon.watchdog_api = Some(GraphicsApi::OpenGl);
        let outputs = list.press(&mut s, last, false);
        assert_eq!(s.horizon.api, last);
        assert_eq!(s.horizon.watchdog_api, None);
        assert!(matches!(outputs.last(), Some(Output::Done)));
        assert!(list.take_picked() && !list.take_picked());
    }
}
