# Days off and working days in the calendar

The calendar under the taskbar clock can mark days off, working days that were moved to a weekend, and name days.
WinRust ships no holiday data and downloads none: the marks come from a text file that you write or get from somebody
you trust. Without the file the calendar looks as before.

Create `%APPDATA%\topbar-days.txt` (UTF-8, what Notepad saves by default), one day per line:

```text
# date, off or work, then a short name (may be left out)
2026-10-01 off National Day
2026-10-02 off
2026-10-10 work Moved from Friday
```

- The date is `year-month-day`. Every year needs its own lines: a year that is not in the file stays unmarked.
- `off` is a day off: its number is red. `work` is a working day: a short bar above its number.
- The name stands under the number, in place of the lunar day where that is shown. A long one is cut there; click the
  day to read it in the line under the month.
- If a day is in the file twice, the last line counts. Lines that cannot be read, such as `# comments`, are skipped.

The file is read each time the calendar opens. A change shows within a second. Delete the file to remove the marks.
