use crate::providers::{Context, DetectedActivity};
use crate::win32::matches_any_ci;

/// Plug-and-play provider driven purely by `customApps` in config.json!
/// Drop any new game/app/project into `config.json` with zero recompiling.
pub fn detect(ctx: &Context<'_>) -> Option<DetectedActivity> {
    for app in &ctx.cfg.custom_apps {
        if !app.enabled {
            continue;
        }
        let matched = ctx
            .windows
            .iter()
            .any(|w| matches_any_ci(&w.process_name, &app.processes));
        if matched {
            return Some(DetectedActivity {
                id: app.id.clone(),
                client_id: ctx.resolve_client_id(&app.client_id),
                activity_type: app.activity_type,
                status_display_type: None,
                details: app.details.clone(),
                state: app.state.clone(),
                large_image_key: app.large_image_key.clone(),
                large_image_text: app.large_image_text.clone(),
                small_image_key: None,
                small_image_text: None,
                start_ts: None,
                end_ts: None,
            });
        }
    }
    None
}
