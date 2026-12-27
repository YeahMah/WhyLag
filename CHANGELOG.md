# Changelog

## 1.9

- Settings, Data: "Send to the developer" sends a report of the last 30 days over the internet, so
  you do not have to send a file yourself. It asks each time, and you can look at the file first.
- Nothing is sent without that click. Files are deleted after 90 days.
- "Export for testing" is called "Save the report" now, and says that the file stays on your PC. The
  file starts with an explanation of its numbers.
- A freeze is no longer blamed on the graphics card when the card only got busy after the freeze began.
- A program can no longer seem to use more than 100% of the processor or the graphics card.
- History: when one program freezes at least three times shortly after each other, it is one row, such
  as "22 times in 49 min". Click it to see each freeze.

## 1.8

- Checkup, Startup: programs are in groups now: those that start with Windows, those turned off, and
  those for all users of the PC. Before, they were in one list and it was hard to tell them apart.
- The checkup counts only programs that you can turn off yourself, so the number goes down when you
  turn one off. Those for all users, often drivers, are mentioned below it.
- A program that you turned off in Windows Settings shows up as soon as you come back to WhyLag?.
- The icon of Windows Security has its real name in the list.
- An export leaves out reports that were damaged when the PC went off.

## 1.7

- Settings, General: "Check for updates" looks for a newer version on GitHub. "Update" downloads it,
  replaces the installed one and opens it again. History and settings stay.
- It looks only when you click, and it sends nothing about you or your PC.
- A download is used only if it is exactly the file that GitHub describes. Otherwise nothing changes.
- The properties of the file show the name and version.
- Version 1.6 and older do not have this button, so the step to 1.7 is still a download by hand.

## 1.6

WhyLag? can now help, not only explain. It changes something only after you allowed it and clicked.

- "Is the PC slow?" on the first page and "Why is the PC slow?" in the menu next to the clock show
  the reason and which programs you can close. It looks at the last two minutes first.
- "Close" asks a program to close, like a click on X, so it can still ask you to save. It is never
  forced, and parts of Windows are never offered. Afterwards you see free memory and processor use
  before and after.
- Programs that start with Windows can be turned off and on again in Checkup, Startup. Those for all
  users and apps from the Microsoft Store still need Windows Settings.
- Settings, Permissions: both are off until you allow them. WhyLag? asks the first time you need one.
- A notice when the PC was busy for a minute while no game is open. It can be turned off.
- A calmer look with four themes: violet, blue, mint and rose, each light or dark. Orange now only
  means that something needs a look. Choose one under Settings, General, Theme.
- A new icon.
- A file with the same version but another build can update the installed program.

## 1.5

- Notices when the processor runs well below its normal speed although it has a lot to do. Heat or
  saving power can cause that. Before, such a freeze often had no clear cause.

## 1.4

- Arabic, from right to left. Choose it under Settings, General, Language. Auto follows Windows.
  Saved files and exports stay in English, and old reports are translated too.
- Checkup on a large screen shows the last 30 days: freezes, full memory and a busy processor.
- "Not sure" is now "No clear cause", together with the part that jumped the most.
- Heat and ping charts are smaller while they are calm, and charts with trouble get more room.

## 1.3.1

- One very long entry no longer hides the other programs that start with Windows.
- Remembered programs get their new name after an update.
- "But something did freeze" says it is in History only when it is.

## 1.3

For everyone, not only for people who play games.

- New page "Checkup": why the PC is slow right now, how it is doing (room on the drives, restarts,
  waiting updates, battery saver) and which programs start with Windows. It only looks.
- Says honestly whether more memory, an SSD or no upgrade at all would help, after a week of use.
- "Used for" in Settings: Gaming, Balanced or Work. Work hides the parts about games, and one click
  brings them back. Gaming puts the graphics card first and shows your last game.
- "Was this right?" under each report, and "But something did freeze" when nothing was noticed. The
  answers stay on this PC until you export them.

## 1.2

- Settings, Data: "Export for testing" saves past freezes, their reports, games and a few facts about
  the PC in one file on the desktop, to send to whoever improves WhyLag?. Nothing is sent by itself.
- Reports also keep which programs used the most, so that wrong answers can be understood later.

## 1.1

- Says "No freeze noticed" when nothing froze, and no longer adds that to History.
- Reads what Windows itself noted: a graphics driver that restarted, disk errors, hardware errors and
  crashes of the program you were using.
- Notices when the PC went off without shutting down, or with a blue screen, and adds it to History.
- Says what stood out, such as "The CPU was too busy", when no single program is to blame.
- Programs have their real names and icons, such as Google Chrome instead of chrome.exe.
- "Internet" is now called "Ping", because it shows how fast a server answers, not the download speed.
- Games say how they went compared to the earlier times you played them.
- The maximized window shows the freezes of the last 7 days next to the live readings.

## 1.0

The first full version.

- Installs itself: open the file once and click Install. WhyLag? is then in the Start menu, and in
  Windows Settings under Installed apps, where you can remove it.
- Opening a newer file offers to update the installed one. History and settings stay.
- "Not now" runs it without installing.

## 0.9.1

- A game is remembered even when WhyLag? is closed or Windows shuts down while you play.
- Videos in a browser are no longer checked for stutters.
- The sum of a game says how often it kept stuttering, instead of counting every single hitch.

## 0.9.0

- The name is now WhyLag? with a question mark. File names stay without it, because Windows does not allow one there.
- Settings has four groups: General, Watching, Notices and Data. The large window shows all of them at once, if the screen has room.
- New choices: colors, staying on top, shortest stutter, sound, and how long history is kept.
- Warns when memory is almost full, or when an NVIDIA graphics card got so hot that it slowed down.
- History lists programs by how often they came up. Click one to see its freezes.
- History remembers games: time played, highest temperature, freezes and stutters. A notice after the game can be turned on.
- History can go back to older freezes.

## 0.8.0

- The window can be maximized, and then shows more: larger charts of the last 1, 5 or 10 minutes, a list of programs, and past freezes next to their reports.
- Go back in time: point at a chart to see what each program used at that second. Click it for a report about that moment.
- The list of programs can be sorted by CPU, memory, graphics card or disk.
- History shows how many freezes each day of the last week had, in the maximized window.
- A short welcome page for new users, with an example report. Open it again from Settings.
- A new icon: a window torn in two.

## 0.7.0

- The window can be minimized to the taskbar.
- Live says at a glance how the PC is doing, with a colored dot.
- Each reading has its own card, color, icon, large number and smooth chart.
- History shows the cause of each freeze as a colored dot.
- A fully used graphics card is no longer shown as a warning, because games do that.

## 0.6.0

- A new look: sliding switches, rounded cards, icons and clearer tabs.
- Shorter explanations in Settings, and the shortcut is shown as keys.
- Says when the notice after a freeze needs another setting to work.

## 0.5.0

- Notices short stutters in games, not only long freezes. It can be turned off.
- Shows the temperature of NVIDIA graphics cards, and says when heat slowed the card down.

## 0.4.0

- Every freeze keeps its full report. Click it in History to open it.
- A small notice after a freeze, once you are out of the game. It can be turned off.
- A dot on the icon when a freeze was noticed that you have not looked at.
- Reports say how long the freeze took, and the charts show when it was.
- Point at a chart to read any second.
- Copy a report as text.
- No longer suggests waiting for a program that already works again.

## 0.3.0

- Notices when a program froze and then closed, and no longer suggests waiting for it.
- The window title shows the version.
- Builds are named by version, such as `WhyLag-0.3.0.exe`.

## 0.2.0

- Watches the graphics card and its memory, and optionally the internet.
- Suggests one thing to try, remembers past freezes and notices them by itself.
- Can start with Windows, and the shortcut can be changed.

## 0.1.0

- Press Ctrl+Alt+W after a freeze to see what caused it: CPU, memory or disk.
