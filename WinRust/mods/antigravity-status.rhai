// name: Antigravity status
// author: Kaankrby
// description: shows what Antigravity is doing (thinking, a tool, idle) as a pill on the bar; needs the winrust-antigravity-status plugin

// The Antigravity half (install it in Antigravity): https://github.com/Kaankrby/winrust-antigravity-status
// It writes `status = ...` and `until = ...` into this mod's settings file
// (%APPDATA%\WinRust\mods\settings\antigravity-status.ini); setting() reads it fresh every time.
// The first run creates that file, empty, which hides the pill.
// While Antigravity is active, the plugin renews `until` (a local time like now()'s):
// once it has passed, every session is gone and the pill hides on its own.
widget "Antigravity" 2.sec {
    let ends = setting("until", "");
    if ends != "" && now() < ends { setting("status", "") } else { "" }
}
