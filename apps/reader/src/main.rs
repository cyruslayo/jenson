#![forbid(unsafe_code)]

mod reader;
mod scenes;

use rune::AppSpec;

fn main() {
    rune::run(AppSpec::<scenes::ReaderState> {
        scenes: scenes::SCENES,
        fonts: reader::APP_FONTS,
        families: (reader::DEFAULT_SANS_FAMILY, reader::DEFAULT_MONO_FAMILY),
        poll: Some(scenes::poll),
        on_key: Some(scenes::on_key),
        ..AppSpec::new(
            "Jenson Reader",
            (1280.0, 800.0),
            reader::init_app,
            scenes::view,
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn smoke_fixture_renders_calm_blocks() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(
            scenes::ReaderState::default(),
            scenes::view,
            (1280.0, 800.0),
            env,
        );
        rt.frame(0.0);
        assert!(rt.find("block:0").is_some(), "first block must be mounted");
        assert!(rt.find("block:1").is_some(), "second block must be mounted");
        let rect0 = rt.presented("block:0").expect("block:0 presented");
        let rect1 = rt.presented("block:1").expect("block:1 presented");
        assert!(
            rect0.0[1] < rect1.0[1],
            "blocks must stack monotonically: {} < {}",
            rect0.0[1],
            rect1.0[1]
        );
    }

    #[test]
    fn fold_scene_mounts_first_block() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut state = scenes::ReaderState::default();
        scenes::fold::enter(&mut state);
        let mut rt = Runtime::new(state, scenes::view, (1280.0, 800.0), env);
        rt.frame(0.0);
        assert!(rt.find("fold:block:0").is_some(), "fold:block:0 must mount");
        assert!(rt.find("fold:spine:0").is_none(), "baseline has zero fold spines");
    }

    #[test]
    fn gloss_scene_mounts_blocks_without_open_glosses() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut state = scenes::ReaderState::default();
        scenes::gloss::enter(&mut state);
        let mut rt = Runtime::new(state, scenes::view, (1280.0, 800.0), env);
        rt.frame(0.0);
        assert!(rt.find("gloss:block:0").is_some(), "gloss:block:0 must mount");
        assert!(rt.find("gloss:block:14").is_some(), "gloss:block:14 must mount");
        assert!(rt.find("gloss:cue:theta_sec1").is_some(), "theta cue must mount");
        assert!(rt.find("gloss:cue:abstract_cite_2").is_some(), "citation cue must mount");
        assert!(rt.find("gloss:margin:10").is_none(), "quiet baseline has no margin cards");
        assert!(rt.find("gloss:interline:10").is_none(), "quiet baseline has no interline cards");
    }

    #[test]
    fn saliency_scene_mounts_blocks_without_wear_marks() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut state = scenes::ReaderState::default();
        scenes::saliency::enter(&mut state);
        let mut rt = Runtime::new(state, scenes::view, (1280.0, 800.0), env);
        rt.frame(0.0);
        assert!(rt.find("sal:block:0").is_some(), "sal:block:0 must mount");
        assert!(rt.find("sal:block:17").is_some(), "sal:block:17 must mount");
        assert!(rt.find("sal:track").is_some(), "saliency scrollbar track must mount");
        assert!(rt.find("sal:mark:2").is_none(), "quiet baseline has zero wear marks");
    }

    #[test]
    fn registered_scenes_match_expected_labs() {
        let names: Vec<&str> = scenes::SCENES.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["smoke", "fold", "gloss", "pipeline", "saliency"]);
    }

    #[test]
    fn pipeline_scene_mounts_blocks_without_folds_or_glosses() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut state = scenes::ReaderState::default();
        scenes::pipeline::enter(&mut state);
        let mut rt = Runtime::new(state, scenes::view, (1280.0, 800.0), env);
        rt.frame(0.0);
        assert!(rt.find("pipe:block:0").is_some(), "pipe:block:0 must mount");
        assert!(rt.find("pipe:block:24").is_some(), "pipe:block:24 must mount");
        assert!(rt.find("pipe:spine:0").is_none(), "quiet baseline has zero fold spines");
        assert!(rt.find("pipe:margin:120").is_none(), "quiet baseline has no margin cards");
        assert!(rt.find("pipe:interline:100").is_none(), "quiet baseline has no interline cards");
    }
}
