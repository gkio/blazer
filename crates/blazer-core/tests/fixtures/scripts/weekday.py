#!/usr/bin/env python3
# @blazer.schemaVersion 1
# @blazer.title Weekday of Date
# @blazer.mode silent
# @blazer.icon 📅
# @blazer.package Dates
# @blazer.argument1 { "type": "text", "placeholder": "Date (YYYY-MM-DD)" }
import datetime, sys
print(datetime.date.fromisoformat(sys.argv[1]).strftime("%A"))
