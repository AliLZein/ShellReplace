Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
here = fso.GetParentFolderName(WScript.ScriptFullName)
' If the app was never built, start the normal Windows desktop instead of a black screen
If fso.FileExists(here & "\target\release\topbar.exe") Then
    shell.Run """" & here & "\auto_update_shell.bat""", 0, False
Else
    shell.Run "explorer.exe"
End If
