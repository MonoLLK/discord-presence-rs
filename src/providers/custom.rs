use crate::providers::{Context, DetectedActivity};
use crate::win32::matches_any_ci;

fn match_app(ctx: &Context<'_>, app: &crate::config::CustomAppConfig) -> Option<DetectedActivity> {
    if !app.enabled {
        return None;
    }
    let matched = ctx
        .windows
        .iter()
        .any(|w| matches_any_ci(&w.process_name, &app.processes));
    if matched {
        Some(DetectedActivity {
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
        })
    } else {
        None
    }
}

pub fn detect_by_id(ctx: &Context<'_>, id: &str) -> Option<DetectedActivity> {
    let app = ctx.cfg.custom_apps.iter().find(|a| a.id == id)?;
    match_app(ctx, app)
}

#[allow(dead_code)]
pub fn detect(ctx: &Context<'_>) -> Option<DetectedActivity> {
    for app in &ctx.cfg.custom_apps {
        if let Some(a) = match_app(ctx, app) {
            return Some(a);
        }
    }
    None
}
