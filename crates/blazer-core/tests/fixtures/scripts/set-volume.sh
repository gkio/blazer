#!/bin/bash
# @blazer.schemaVersion 1
# @blazer.title Set Volume
# @blazer.mode silent
# @blazer.icon 🔊
# @blazer.package System
# @blazer.argument1 { "type": "dropdown", "placeholder": "Level", "data": [{"title": "Mute", "value": "0"}, {"title": "Half", "value": "50"}, {"title": "Full", "value": "100"}] }
osascript -e "set volume output volume $1"
echo "Volume $1%"
