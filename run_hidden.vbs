Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
here = fso.GetParentFolderName(WScript.ScriptFullName)
exe = here & "\target\release\topbar.exe"

' If the app was never built, start the normal Windows desktop instead of a black screen
If fso.FileExists(exe) Then
    Do
        shell.Run """" & exe & """", 0, True
        If Not IsShellReplaceConfigured(shell) Then Exit Do
        WScript.Sleep 2000
    Loop
Else
    shell.Run "explorer.exe"
End If

Function IsShellReplaceConfigured(wsh)
    On Error Resume Next
    Err.Clear
    command = wsh.RegRead("HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell")
    If Err.Number <> 0 Then
        IsShellReplaceConfigured = False
        Err.Clear
    Else
        IsShellReplaceConfigured = (InStr(1, command, WScript.ScriptFullName, vbTextCompare) > 0)
    End If
    On Error GoTo 0
End Function
