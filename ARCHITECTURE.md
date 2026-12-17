[Editor Name] — System Architecture


1. Overview & Goals

Vision: A standalone Bevy-based game editor binary that opens external project workspaces, dynamically loads compiled game logic (cdylib), and hot-reloads code, assets, and shaders without restarting the editor.

Core Goals

• Decoupled Binary: Editor compiles once as its own executable; user projects compile independently as dynamic libraries.
• Fast Iteration: Sub-second shader/asset reloads and state-preserving code reloads.
• Curated UI & Extensibility: Opinionated design system (driven by Figma tokens) with a safe, constrained SDK for custom project inspectors and gizmos.

Non-Goals (Out of Scope for v1)

• Example: Multi-user network collaboration, built-in terrain sculpting, or shipping standalone console builds.

2. Crate & Process Topology

How the workspace is split to prevent circular dependencies and duplicate Bevy engine symbols across the FFI boundary.
Show Code
Download diagram SVG
• editor_bin: Owns the main App, OS window, editor cameras, scene hierarchy, and hot-reload state machine.
• editor_sdk: The shared contract crate. Defines the plugin entry point (extern "C"), safe UI builder wrappers, and reflection registration traits.
• user_project: Compiles against editor_sdk and Bevy (using dynamic linking or a shared dylib target to avoid duplicate type IDs).

3. Core Lifecycles


A. Project Load Sequence

1. User selects a project directory containing Project.toml, assets/, and src/.
2. editor_bin mounts the project's assets/ folder into Bevy's AssetServer virtual source.
3. editor_bin triggers cargo build on user_project (or loads existing build artifact).
4. editor_bin opens the cdylib, invokes the SDK registration hook, merges reflected components into the AppTypeRegistry, and loads the default scene.

B. Frame Execution Split (Editor Mode vs. Play Mode)

• Editor Entities (EditorOnly marker): Editor cameras, grid, selection outlines, transform gizmos. Always active.
• Scene Entities: Game world entities loaded from scene files.
	• Edit Mode: Game simulation schedules are paused; only editor gizmos, camera controls, and render extraction run.
	• Play Mode: World state is snapshotted/cloned; game schedules tick normally; stopping Play Mode restores the pre-play snapshot.

C. Hot-Reload Sequence (cdylib)

1. File watcher detects changes in user_project/src/ -> spawns background cargo build.
2. On build success, editor pauses game schedules and serializes current Scene Entities (via DynamicScene) into memory.
3. Editor tears down systems/resources owned by the guest library and drops/unloads the old Library handle.
4. Editor copies the new .dll/.so to a temp path (to bypass OS file locks), loads it, re-registers types/systems, and deserializes the scene snapshot back into the World.

4. Subsystems (Link to Detailed RFCs)

Keep implementation details out of this file—link to small, single-system docs as you build them:
• Dynamic Loading & ABI Boundary: docs/rfcs/001-cdylib-boundary.md (To be written)
• Asset Database & Shader Pipeline: docs/rfcs/002-asset-shader-pipeline.md (To be written)
• UI Design System & Plugin SDK: docs/rfcs/003-ui-extensibility.md (To be written)

5. Architecture Decision Records (ADRs)

Short explanations of why key choices were made (useful context when prompting LLMs):
• ADR-001: Native cdylib over WASM/Scripting
	• Context: Need native GPU/ECS performance and direct Rust ergonomics without maintaining a separate scripting language binding layer.
	• Trade-off: Faster execution and direct Bevy API access, at the cost of strict ABI discipline and careful teardown before dlclose to avoid UB.
• ADR-002: Constrained UI Builder over Raw Toolkit Access
	• Context: Prevent layout bugs and inconsistent styling across editor panels and third-party plugins.
	• Trade-off: Plugins use high-level SDK layout primitives styled via Figma design tokens rather than arbitrary raw UI calls.
