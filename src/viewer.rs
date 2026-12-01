//! bevy_ui crash screen (feature `viewer`).
//!
//! The `viewer` feature enables Bevy 0.20's UI renderer, text, default font,
//! UI widgets, and picking features.
//!
//! The screen uses `Node`/`Text`, the `ui_widgets::Button` widget and
//! `Activate` observers. Platform-independent actions stay in this module so
//! the screen can be adapted if a future Bevy release changes its UI API.
//!
//! Scrolling: drag with a finger / the mouse, or use arrow keys / PageUp/Down.
//! Text can't be selected in bevy_ui; use Copy or Share.

use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::Pressed;
use bevy::ui_widgets::{observe, Activate, Button as UiButton};

use crate::{platform, CrashReport};

const BG: Color = Color::srgb(0.07, 0.07, 0.09);
const BTN: Color = Color::srgb(0.20, 0.22, 0.30);
const BTN_HOVER: Color = Color::srgb(0.28, 0.31, 0.42);
const BTN_PRESSED: Color = Color::srgb(0.30, 0.55, 0.35);

/// Run the crash screen as the whole app, then return. Call from `main()`
/// instead of building your game. "Launch game" acknowledges the report and
/// restarts the process, so the next start runs the game normally.
pub fn run(report: CrashReport) {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins(CrashViewerPlugin::new(report))
        .run();
}

pub struct CrashViewerPlugin {
    report: CrashReport,
    max_chars: usize,
}

impl CrashViewerPlugin {
    pub fn new(report: CrashReport) -> Self {
        Self {
            report,
            max_chars: 20_000,
        }
    }
    /// Characters of the report rendered on screen (Copy/Share send everything).
    pub fn max_chars(mut self, n: usize) -> Self {
        self.max_chars = n;
        self
    }
}

impl Plugin for CrashViewerPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ViewerData {
            display: self.report.display_text(self.max_chars),
            report: self.report.clone(),
        })
        .insert_resource(ClearColor(BG))
        .add_systems(Startup, setup)
        .add_systems(Update, (button_appearance_system, scroll_system));
    }
}

/// Add to the real game: calls `crashview::mark_healthy()` after N frames.
pub struct CrashviewHealthyPlugin {
    pub after_frames: u32,
}

impl Default for CrashviewHealthyPlugin {
    fn default() -> Self {
        Self { after_frames: 120 }
    }
}

impl Plugin for CrashviewHealthyPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(HealthyAfter(self.after_frames))
            .add_systems(Update, healthy_system);
    }
}

#[derive(Resource)]
struct HealthyAfter(u32);

fn healthy_system(mut frames: Local<u32>, after: Res<HealthyAfter>) {
    if *frames < after.0 {
        *frames += 1;
        if *frames == after.0 {
            crate::mark_healthy();
        }
    }
}

#[derive(Resource)]
struct ViewerData {
    report: CrashReport,
    display: String,
}

#[derive(Component, Clone, Copy)]
enum Action {
    Copy,
    Share,
    Launch,
    Quit,
}

#[derive(Component)]
struct StatusText;
#[derive(Component)]
struct Viewport;
#[derive(Component)]
struct ScrollText;

fn setup(mut commands: Commands, data: Res<ViewerData>) {
    commands.spawn(Camera2d);
    commands
        .spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(12.0)),
            row_gap: Val::Px(8.0),
            ..default()
        })
        .with_children(|root| {
            root.spawn((
                Text::new("The game crashed last time"),
                TextFont {
                    font_size: FontSize::Px(22.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            root.spawn((
                Text::new(data.report.headline()),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.65, 0.55)),
            ));
            root.spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(8.0),
                row_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|row| {
                for (label, action) in [
                    ("Copy", Action::Copy),
                    ("Share", Action::Share),
                    ("Launch game", Action::Launch),
                    ("Quit (keep report)", Action::Quit),
                ] {
                    row.spawn((
                        UiButton,
                        Hovered::default(),
                        Node {
                            padding: UiRect::axes(Val::Px(16.0), Val::Px(12.0)),
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        BackgroundColor(BTN),
                        action,
                        observe(move |_activate: On<Activate>,
                            data: Res<ViewerData>,
                            mut status: Query<&mut Text, With<StatusText>>| {
                                let message = run_action(action, &data.report);
                                for mut text in &mut status {
                                    text.0 = message.clone();
                                }
                            }),
                    ))
                    .with_children(|b| {
                        b.spawn((
                            Text::new(label),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..default()
                            },
                            TextColor(Color::WHITE),
                        ));
                    });
                }
            });
            root.spawn((
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::srgb(0.6, 0.9, 0.6)),
                StatusText,
            ));
            root.spawn((
                Node {
                    flex_grow: 1.0,
                    width: Val::Percent(100.0),
                    overflow: Overflow::clip(),
                    ..default()
                },
                Viewport,
            ))
            .with_children(|vp| {
                vp.spawn((
                    Text::new(data.display.clone()),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.85, 0.85, 0.85)),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(0.0),
                        left: Val::Px(0.0),
                        width: Val::Percent(100.0),
                        ..default()
                    },
                    ScrollText,
                ));
            });
        });
}

fn run_action(action: Action, report: &CrashReport) -> String {
    match action {
        Action::Copy => match report.copy_to_clipboard() {
            Ok(()) => "Copied to clipboard".to_string(),
            Err(e) => format!("Copy failed: {e}"),
        },
        Action::Share => match report.share() {
            Ok(()) => "Opening share sheet...".to_string(),
            Err(e) => format!("Share failed: {e}"),
        },
        Action::Launch => {
            if let Err(e) = report.acknowledge() {
                return format!("Could not archive the report: {e}");
            }
            match platform::restart_app() {
                // On success the process exits and never gets here.
                Ok(()) => String::new(),
                Err(e) => format!(
                    "Report archived, but auto-restart failed ({e}). Just open the app again."
                ),
            }
        }
        Action::Quit => std::process::exit(0),
    }
}

fn button_appearance_system(
    mut buttons: Query<(&Hovered, Has<Pressed>, &mut BackgroundColor), With<UiButton>>,
) {
    for (hovered, pressed, mut background) in &mut buttons {
        *background = if pressed {
            BackgroundColor(BTN_PRESSED)
        } else if hovered.get() {
            BackgroundColor(BTN_HOVER)
        } else {
            BackgroundColor(BTN)
        };
    }
}

#[allow(clippy::too_many_arguments)] // Bevy injects these independent input, window, and UI queries.
fn scroll_system(
    touches: Res<Touches>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    viewport: Query<&ComputedNode, With<Viewport>>,
    mut text: Query<(&mut Node, &ComputedNode), With<ScrollText>>,
    mut scroll: Local<f32>,
) {
    let mut delta = 0.0;
    for t in touches.iter() {
        delta -= t.delta().y;
    }
    if mouse_buttons.pressed(MouseButton::Left) {
        delta -= mouse_motion.delta.y;
    }
    if keys.pressed(KeyCode::ArrowDown) {
        delta += 8.0;
    }
    if keys.pressed(KeyCode::ArrowUp) {
        delta -= 8.0;
    }
    if keys.just_pressed(KeyCode::PageDown) {
        delta += 400.0;
    }
    if keys.just_pressed(KeyCode::PageUp) {
        delta -= 400.0;
    }

    let scale = windows
        .iter()
        .next()
        .map(|w| w.scale_factor())
        .filter(|s| *s > 0.0)
        .unwrap_or(1.0);
    let view_h = viewport.iter().next().map(|c| c.size().y).unwrap_or(0.0);
    for (mut node, computed) in &mut text {
        let max = ((computed.size().y - view_h) / scale).max(0.0);
        *scroll = (*scroll + delta).clamp(0.0, max);
        node.top = Val::Px(-*scroll);
    }
}
