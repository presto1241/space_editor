use bevy::prelude::*;
use space_editor_core::prelude::*;
use space_editor_tabs::EditorFocus;
use space_shared::EditorState;
use space_undo::UndoRedo;

use crate::ui_plugin::ShowEditorUi;

/// Hotkeys that work from anywhere in the editor, as long as no popup, window or text box has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub enum EditorGlobalHotkey {
    Undo,
    Redo,
    DeleteSelected,
    DeleteSelectedAlt,
    ToggleWorldInspector,
}

impl Hotkey for EditorGlobalHotkey {
    fn name(&self) -> String {
        match self {
            Self::Undo => "Undo".to_string(),
            Self::Redo => "Redo".to_string(),
            Self::DeleteSelected => "Delete selected entities".to_string(),
            Self::DeleteSelectedAlt => "Delete selected entities (alternate)".to_string(),
            Self::ToggleWorldInspector => "Toggle world inspector".to_string(),
        }
    }
}

/// Registers the global hotkeys and the systems that act on them.
pub struct EditorGlobalHotkeysPlugin;

impl Plugin for EditorGlobalHotkeysPlugin {
    #[cfg(not(tarpaulin_include))]
    fn build(&self, app: &mut App) {
        app.editor_hotkey(
            EditorGlobalHotkey::Undo,
            vec![KeyCode::ControlLeft, KeyCode::KeyZ],
        );
        app.editor_hotkey(
            EditorGlobalHotkey::Redo,
            vec![KeyCode::ControlLeft, KeyCode::ShiftLeft, KeyCode::KeyZ],
        );
        app.editor_hotkey(
            EditorGlobalHotkey::DeleteSelected,
            vec![KeyCode::ControlLeft, KeyCode::ShiftLeft, KeyCode::Delete],
        );
        app.editor_hotkey(
            EditorGlobalHotkey::DeleteSelectedAlt,
            vec![KeyCode::ControlLeft, KeyCode::ShiftLeft, KeyCode::Backspace],
        );
        app.editor_hotkey(EditorGlobalHotkey::ToggleWorldInspector, vec![KeyCode::Escape]);

        app.add_systems(
            Update,
            undo_hotkeys
                .run_if(in_state(EditorState::Editor).and_then(in_state(ShowEditorUi::Show))),
        );
        // Stale popup or window state would keep hotkeys dead once the editor ui stops drawing
        app.add_systems(OnExit(EditorState::Editor), reset_editor_focus);
        app.add_systems(OnEnter(ShowEditorUi::Hide), reset_editor_focus);
    }
}

/// Turns the undo and redo hotkeys into undo messages.
pub fn undo_hotkeys(
    hotkeys: Res<ButtonInput<EditorGlobalHotkey>>,
    mut undo: MessageWriter<UndoRedo>,
) {
    if hotkeys.just_pressed(EditorGlobalHotkey::Undo) {
        undo.write(UndoRedo::Undo);
        info!("Undo command");
    }
    if hotkeys.just_pressed(EditorGlobalHotkey::Redo) {
        undo.write(UndoRedo::Redo);
        info!("Redo command");
    }
}

/// Clears the focus state so nothing left over from the last editor frame blocks input.
pub fn reset_editor_focus(mut focus: ResMut<EditorFocus>) {
    focus.reset();
}
