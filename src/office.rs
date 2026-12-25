// Documents are converted by your installed Microsoft Office, so nothing extra sits in memory
use std::{os::windows::process::CommandExt, path::Path, process::Command};

pub fn formats(path: &str) -> &'static [&'static str] {
    let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "xlsx" | "xls" | "csv" => &["pdf", "csv", "xlsx"],
        "docx" | "doc" | "rtf" | "txt" => &["pdf", "docx", "txt"],
        "pptx" | "ppt" => &["pdf"],
        "pdf" => &["docx", "txt"],
        _ if image::ImageFormat::from_path(path).is_ok() => &["png", "jpg", "webp", "bmp", "gif", "ico"],
        _ => &[],
    }
}

pub fn convert(path: &str, format: &str) -> bool {
    let target = Path::new(path).with_extension(format);
    if target.exists() {
        return false;
    }
    let kind = formats(path);
    let script = if kind.contains(&"xlsx") {
        let save = match format {
            "pdf" => "$d.ExportAsFixedFormat(0,$env:DST)",
            "csv" => "$d.SaveAs($env:DST,62)",
            _ => "$d.SaveAs($env:DST,51)",
        };
        format!("$a=New-Object -ComObject Excel.Application; $a.DisplayAlerts=$false; try {{ $d=$a.Workbooks.Open($env:SRC,0,$true); {save}; $d.Close($false) }} finally {{ $a.Quit() }}")
    } else if kind == ["pdf"] {
        "$a=New-Object -ComObject PowerPoint.Application; $d=$a.Presentations.Open($env:SRC,-1,0,0); $d.SaveAs($env:DST,32); $d.Close(); if($a.Presentations.Count -eq 0){$a.Quit()}".into()
    } else {
        let code = match format {
            "pdf" => 17,
            "docx" => 16,
            _ => 2,
        };
        format!("$a=New-Object -ComObject Word.Application; $a.DisplayAlerts=0; try {{ $d=$a.Documents.Open($env:SRC,$false,$true); $d.SaveAs2($env:DST,{code}); $d.Close($false) }} finally {{ $a.Quit() }}")
    };
    // Paths travel as variables, so odd file names can't break the command
    let ran = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .env("SRC", path)
        .env("DST", &target)
        .creation_flags(0x0800_0000)
        .status();
    ran.is_ok() && target.exists()
}
