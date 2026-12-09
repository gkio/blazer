#!/usr/bin/osascript
# @blazer.schemaVersion 1
# @blazer.title Paste as Plain Text
# @blazer.mode silent
# @blazer.icon 📋
# @blazer.package Text
set the clipboard to (the clipboard as text)
tell application "System Events" to keystroke "v" using command down
