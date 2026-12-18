use bevy::{prelude::*, window::PrimaryWindow};
use bevy_egui::EguiContexts;
use space_shared::toast::*;

#[derive(Default)]
pub struct MouseCheck;

impl Plugin for MouseCheck {
    #[cfg(not(tarpaulin_include))]
    fn build(&self, app: &mut App) {
        app.init_resource::<PointerContextCheck>()
            .add_systems(Startup, initialize_mouse_context)
            .add_systems(PreUpdate, update_mouse_context);
    }
}

#[derive(Resource)]
pub struct PointerContextCheck {
    pointer_is_valid: bool,
    primary_window: Option<Entity>,
}

impl Default for PointerContextCheck {
    fn default() -> Self {
        Self {
            pointer_is_valid: true,
            primary_window: None,
        }
    }
}

pub fn initialize_mouse_context(
    mut toast: MessageWriter<ToastMessage>,
    mut pointer_ctx: ResMut<PointerContextCheck>,
    window_q: Query<Entity, With<PrimaryWindow>>,
) {
    if let Ok(window_id) = window_q.single() {
        pointer_ctx.primary_window = Some(window_id);
    } else {
        toast.write(ToastMessage::new(
            "Could not get Primary Window",
            ToastKind::Error,
        ));
        error!("could not get Primary Window");
    }
}

pub fn update_mouse_context(
    mut pointer_ctx: ResMut<PointerContextCheck>,
    mut egui_ctxs: EguiContexts,
) {
    // The egui context lives on the primary camera, which may not exist for the first frames.
    // No context means egui can't be claiming the pointer
    let Ok(ctx) = egui_ctxs.ctx_mut() else {
        pointer_ctx.pointer_is_valid = true;
        return;
    };
    pointer_ctx.pointer_is_valid = !ctx.egui_wants_pointer_input();
}
