#!/usr/bin/env python3
# @blazer.schemaVersion 1
# @blazer.title Title Case Clipboard
# @blazer.mode inline
# @blazer.package Text
# @blazer.icon ./images/title-case.png
import subprocess
text = subprocess.run(["pbpaste"], capture_output=True, text=True).stdout
print(text.title())
