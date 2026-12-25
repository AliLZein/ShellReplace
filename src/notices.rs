// Watches Windows notifications so they can appear under the drop-down
use std::time::Duration;
use windows::UI::Notifications::{KnownNotificationBindings, Management::UserNotificationListener, NotificationKinds, UserNotification};

fn words(note: &UserNotification) -> Option<(String, String)> {
    let app = note.AppInfo().ok()?.DisplayInfo().ok()?.DisplayName().ok()?.to_string();
    let binding = note.Notification().ok()?.Visual().ok()?.GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?).ok()?;
    let lines: Vec<String> = binding.GetTextElements().ok()?.into_iter().filter_map(|t| t.Text().ok()).map(|t| t.to_string()).collect();
    Some((app, lines.join("  ·  ")))
}

pub fn watch(show: impl Fn(String, String) + Send + 'static) {
    std::thread::spawn(move || {
        let Ok(listener) = UserNotificationListener::Current() else { return };
        let _ = listener.RequestAccessAsync().and_then(|a| a.join());
        let mut newest = None;
        loop {
            if let Ok(list) = listener.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) {
                let seen = newest.unwrap_or(u32::MAX);
                let mut top = newest.unwrap_or(0);
                for note in list {
                    let id = note.Id().unwrap_or(0);
                    top = top.max(id);
                    if id > seen {
                        if let Some((app, text)) = words(&note) {
                            show(app, text);
                        }
                    }
                }
                newest = Some(top);
            }
            std::thread::sleep(Duration::from_millis(1500));
        }
    });
}
