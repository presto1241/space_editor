use bevy_egui::egui;

/// Remaining screen rect plus how many root uis were handed out in the same pass
#[derive(Clone, Copy)]
struct RootState {
    pass: u64,
    rect: egui::Rect,
    count: u32,
}

/// Runs `add_contents` on a root ui covering the screen space not yet used by earlier panels.
///
/// egui panels size themselves from their parent ui instead of the context now. The editor
/// draws its panels from separate systems, so this carries the leftover rect between them.
pub fn with_root_ui<R>(
    ctx: &egui::Context,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let state_id = egui::Id::new("editor_root_ui_state");
    let pass = ctx.cumulative_pass_nr();

    // A new pass starts again from the whole viewport
    let previous: Option<RootState> = ctx.data(|data| data.get_temp(state_id));
    let state = match previous {
        Some(state) if state.pass == pass => state,
        _ => RootState {
            pass,
            rect: ctx.viewport_rect(),
            count: 0,
        },
    };

    let mut root_ui = egui::Ui::new(
        ctx.clone(),
        egui::Id::new(("editor_root_ui", state.count)),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(state.rect),
    );

    let result = add_contents(&mut root_ui);

    let next = RootState {
        pass,
        rect: root_ui.available_rect_before_wrap(),
        count: state.count + 1,
    };
    ctx.data_mut(|data| data.insert_temp(state_id, next));

    result
}
