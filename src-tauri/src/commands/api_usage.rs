use tauri::Window;

fn ensure_main_window(window: &Window) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("API usage access is only allowed from the main window".into())
    }
}

#[tauri::command]
pub fn get_api_usage_summary(window: Window) -> Result<crate::api_usage::ApiUsageSummary, String> {
    ensure_main_window(&window)?;
    crate::api_usage::summary()
}

#[tauri::command]
pub fn reset_api_usage(window: Window) -> Result<crate::api_usage::ApiUsageSummary, String> {
    ensure_main_window(&window)?;
    crate::api_usage::reset()?;
    crate::api_usage::summary()
}
