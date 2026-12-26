# Application commands in the desktop background menu

This optional menu applies only to the rust-explorer desktop, not folder windows or selected icons. It is empty by default. It does not use Windows Shell extensions.

Create a UTF-8 `.tsv` file in `%LOCALAPPDATA%\WinRust\desktop-menu.d`, one file per application group:

1. Group label.
2. Absolute drive-letter path to an `.exe`. Do not add surrounding quotes.
3. One line per action: its label, then a tab before each argument. Spaces stay part of the argument; quotes are literal. An action can have no arguments.

For example, with tabs separating the command label from its argument:

```text
Text tools
C:\Windows\System32\notepad.exe
Open Notepad
Open desktop notes	C:\Users\Example\Desktop\notes.txt
```

Optional appearance goes in a sibling directory with the same stem as the registration (`tools.tsv` → `tools.appearance`):

- `group.png` supplies the first-level icon; `1.png`, `2.png`, and so on supply the icons for each action in file order. Use transparent PNGs up to 128 × 128 pixels and 128 KiB. WinRust uses only the alpha channel and paints it in the native menu's icon color. Missing or invalid images keep the stock appearance (the group glyph, or no action icon).
- `width.txt` can contain the submenu's content width in logical pixels, from 100 to 600. Windows adds its native menu framing. Long labels can be ellipsized; row height and hit testing are unchanged. An absent or invalid width uses the original text measurement. The shared first-level desktop menu always keeps its native width.
- Set `placement.txt` to `direct` to put a single action directly in the desktop menu. The row uses the action's label and `1.png`, not the group label or icon. It ignores `width.txt`. A missing or invalid value, or a registration with multiple actions, keeps the normal submenu. To add several direct rows, use a separate registration for each action.

Older builds still show the normal submenu when they do not recognize the placement option. For temporary registrations, write the appearance files before publishing the TSV and remove the appearance directory after removing the TSV.

Remove the file to remove the group. Changes appear the next time the desktop menu opens. Only add commands you trust; they are launched as the desktop user and only when selected. Invalid files do not change the built-in menu. Keep the directory dedicated to menu files. WinRust displays up to 16 valid groups in filename order; invalid files, expired registrations, and appearance directories do not count toward that limit. Registration and appearance files must be local, not links or offline placeholders. Each file can contain up to 16 actions and 16 KiB, with labels up to 120 characters.

For an application that owns its entry only while running, append two tab-separated decimal numbers to the group label: the owning process ID and its window handle. WinRust checks that the window still belongs to that process both when showing the group and when the user selects its action. Write registrations via a temporary file and rename it into the menu directory so that the desktop never reads a partial group. Remove the file on exit; use a process-specific filename for temporary registrations.
