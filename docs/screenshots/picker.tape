# VHS tape for the README screenshots and demo GIF. Run `just screenshots`,
# which fills a made-up home folder (demo-home.sh) and sets DEMO to it.
Output docs/screenshots/demo.gif

Set Shell bash
Set FontSize 16
Set Width 1200
Set Height 640
Set Padding 16
# A theme with dark ANSI colors: the treemap's white labels need them.
Set Theme "Builtin Tango Dark"
Set TypingSpeed 40ms

Hide
Type `export PATH="$DEMO/bin:$PATH" PS1='$ '; clear`
Enter
Show

Type "disk-cleanup scan"
Sleep 300ms
Enter
Sleep 2.5s
Screenshot docs/screenshots/scan.png
Sleep 1.5s

Type "disk-cleanup clean"
Sleep 300ms
Enter
Sleep 2.5s
Screenshot docs/screenshots/picker.png
Sleep 1s

Down
Sleep 400ms
Down
Sleep 400ms
Down
Sleep 600ms
Screenshot docs/screenshots/picker-details.png
Space
Sleep 800ms

Type "t"
Sleep 1.5s
Screenshot docs/screenshots/treemap.png
Type "t"
Sleep 800ms

Enter
Sleep 1s
Screenshot docs/screenshots/confirm.png
Sleep 1s
Type "n"
Sleep 400ms
Type "q"
Sleep 800ms
