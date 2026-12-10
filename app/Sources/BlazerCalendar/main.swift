// BlazerCalendar: the assistant's access to the user's calendars, through
// EventKit (every account Calendar.app has: iCloud, Google, Exchange...).
// Ships inside Blazer.app; the assistant runs it and reads its JSON.
//
//   BlazerCalendar calendars
//   BlazerCalendar events --from 2026-12-10 --to 2026-12-11 [--calendar Boo]
//   BlazerCalendar add --title "Gym" --start 2026-12-10T19:00 [--end 2026-12-10T20:00] [--calendar Boo]
//                      [--location …] [--notes …] [--url …] [--alert 15] [--all-day]
//   BlazerCalendar update --id <id> [--occurrence <start>] [--title …] [--start …] [--end …] [--calendar …]
//                         [--location …] [--notes …] [--url …] [--alert 15]
//   BlazerCalendar delete --id <id> [--occurrence <start>]
//
// Dates are 2026-12-10 (a day) or 2026-12-10T15:00[:00][Z|+02:00]; without an
// offset, local time. --to is exclusive. Times come back with an offset. For
// all-day events --end is the last day, inclusive. Repeating events need
// --occurrence (the occurrence's start); a change applies to that occurrence
// only. Errors are {"error": "…"} with exit status 1.
//
// References: occurrence lookup after mattt/iMCP (App/Services/Calendar.swift)
// and schappim/ekctl (EventKitManager.swift): match the id or its "/RID="
// form, and the start or occurrenceDate, within a second; refuse rather than
// fall back to the series' first occurrence. Four-year range limit:
// EKEventStore.predicateForEvents documentation. All-day ends: Apple TN3130.

import EventKit
import Foundation

let store = EKEventStore()
/// Days in the user's calendar and time zone, so daylight-saving days keep
/// their real length.
let localCalendar = Calendar.current

// MARK: - Output

func emit(_ value: Any) {
    guard let data = try? JSONSerialization.data(withJSONObject: value, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) else {
        fail("could not encode the result")
    }
    FileHandle.standardOutput.write(data + Data("\n".utf8))
}

func fail(_ message: String) -> Never {
    let data = (try? JSONSerialization.data(withJSONObject: ["error": message], options: .withoutEscapingSlashes)) ?? Data()
    FileHandle.standardOutput.write(data + Data("\n".utf8))
    exit(1)
}

/// 2026-12-10T15:00:00+02:00, in the local time zone.
func moment(_ date: Date) -> String {
    date.formatted(Date.ISO8601FormatStyle(timeZoneSeparator: .colon, timeZone: .current))
}

/// 2026-12-10, in the local time zone.
func day(_ date: Date) -> String {
    date.formatted(Date.ISO8601FormatStyle(timeZone: .current).year().month().day())
}

// MARK: - Input

/// `--key value` pairs, and `--flag`s without a value.
func options(_ arguments: ArraySlice<String>) -> [String: String] {
    var result: [String: String] = [:]
    var key: String?
    for argument in arguments {
        if argument.hasPrefix("--") {
            if let key { result[key] = "" }
            key = String(argument.dropFirst(2))
        } else if let current = key {
            result[current] = argument
            key = nil
        } else {
            fail("unexpected argument \(argument)")
        }
    }
    if let key { result[key] = "" }
    return result
}

/// A day, or a moment.
struct When {
    let date: Date
    let isDay: Bool
}

/// Strict: exactly the formats in the header, and only dates that exist
/// (2026-02-30 is refused, not read as 2 March).
func when(_ text: String) -> When {
    let pattern = /(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.\d{1,3})?)?(Z|[+-]\d{2}:?\d{2})?)?/
    guard let match = text.wholeMatch(of: pattern) else {
        fail("unreadable date \(text): use 2026-12-10, 2026-12-10T15:00 or 2026-12-10T15:00+02:00")
    }
    var parts = DateComponents()
    parts.calendar = Calendar(identifier: .gregorian)
    parts.timeZone = .current
    parts.year = Int(match.output.1)
    parts.month = Int(match.output.2)
    parts.day = Int(match.output.3)
    let isDay = match.output.4 == nil
    if let hour = match.output.4, let minute = match.output.5 {
        parts.hour = Int(hour)
        parts.minute = Int(minute)
        parts.second = match.output.6.flatMap { Int($0) } ?? 0
        if let zone = match.output.7 {
            let digits = zone.filter(\.isNumber)
            let offset = (Int(digits.prefix(2)) ?? 0) * 3600 + (Int(digits.suffix(2)) ?? 0) * 60
            parts.timeZone = TimeZone(secondsFromGMT: zone.hasPrefix("-") ? -offset : offset)
        }
    }
    guard parts.isValidDate, let date = parts.date else { fail("no such date: \(text)") }
    return When(date: date, isDay: isDay)
}

/// The calendar called `name`, case-insensitively; "Boo@iCloud" picks one
/// account when two calendars share a title.
func calendar(named name: String) -> EKCalendar {
    let parts = name.split(separator: "@", maxSplits: 1).map(String.init)
    guard let title = parts.first else { fail("--calendar needs a name") }
    let account = parts.count > 1 ? parts[1] : nil
    let matches = store.calendars(for: .event).filter { calendar in
        calendar.title.caseInsensitiveCompare(title) == .orderedSame
            && (account.map { calendar.source.title.localizedCaseInsensitiveContains($0) } ?? true)
    }
    guard let first = matches.first else { fail("no calendar named \(name); run `calendars` to list them") }
    guard matches.count == 1 else {
        fail("\(matches.count) calendars are named \(title) (\(matches.map(\.source.title).joined(separator: ", "))): add @account")
    }
    return first
}

// MARK: - Events

func describe(_ calendar: EKCalendar) -> [String: Any] {
    [
        "id": calendar.calendarIdentifier,
        "title": calendar.title,
        "account": calendar.source.title,
        "writable": calendar.allowsContentModifications,
    ]
}

func describe(_ event: EKEvent) -> [String: Any] {
    var result: [String: Any] = [
        "id": event.eventIdentifier ?? "",
        // The server's id: the same on every device, kept across syncs.
        "externalId": event.calendarItemExternalIdentifier ?? "",
        "title": event.title ?? "",
        "allDay": event.isAllDay,
        "calendar": event.calendar.title,
        "account": event.calendar.source.title,
        "repeats": event.hasRecurrenceRules,
    ]
    if event.isAllDay {
        // EventKit ends all-day events at 23:59:59 of their last day.
        result["start"] = day(event.startDate)
        result["lastDay"] = day(event.endDate)
    } else {
        result["start"] = moment(event.startDate)
        result["end"] = moment(event.endDate)
    }
    // What --occurrence takes; stays put when an occurrence is moved.
    if event.hasRecurrenceRules { result["occurrence"] = moment(event.occurrenceDate ?? event.startDate) }
    if let location = event.location, !location.isEmpty { result["location"] = location }
    if let notes = event.notes, !notes.isEmpty { result["notes"] = notes }
    if let url = event.url { result["url"] = url.absoluteString }
    if let attendees = event.attendees, !attendees.isEmpty {
        result["attendees"] = attendees.map { $0.name ?? $0.url.absoluteString.replacingOccurrences(of: "mailto:", with: "") }
    }
    return result
}

/// The event `--id` names; for a repeating one, the occurrence `--occurrence`
/// names. Never guesses: a missing or unmatched occurrence is an error.
func target(_ options: [String: String]) -> EKEvent {
    guard let id = options["id"], !id.isEmpty else { fail("--id is required") }
    guard let series = store.event(withIdentifier: id) else { fail("no event with id \(id); it may have changed, list the events again") }
    guard series.hasRecurrenceRules || options["occurrence"] != nil else { return series }
    guard let text = options["occurrence"], !text.isEmpty else {
        fail("“\(series.title ?? id)” repeats: pass --occurrence with the start of the one you mean")
    }
    let start = when(text).date
    let window = localCalendar.dateInterval(of: .day, for: start) ?? DateInterval(start: start, duration: 86_400)
    let predicate = store.predicateForEvents(withStart: window.start, end: window.end, calendars: [series.calendar])
    let match = store.events(matching: predicate).first { event in
        guard let eventID = event.eventIdentifier, eventID == id || eventID.hasPrefix(id + "/") else { return false } // "/RID=…": edited occurrence
        return [event.startDate, event.occurrenceDate].contains { abs(($0 ?? .distantPast).timeIntervalSince(start)) < 1 }
    }
    guard let match else { fail("“\(series.title ?? id)” has no occurrence starting at \(text)") }
    return match
}

func apply(_ options: [String: String], to event: EKEvent) {
    if let title = options["title"] { event.title = title }
    if options["all-day"] != nil { event.isAllDay = true }
    if let text = options["start"] {
        let start = when(text)
        if start.isDay { event.isAllDay = true }
        let length = event.endDate.timeIntervalSince(event.startDate)
        event.startDate = start.date
        // Moving keeps the length; an all-day event becomes one day long.
        if options["end"] == nil { event.endDate = event.isAllDay ? start.date : start.date.addingTimeInterval(length) }
    }
    if let text = options["end"] {
        let end = when(text)
        guard !event.isAllDay || end.isDay else { fail("an all-day event needs --end as a day, like 2026-12-12") }
        event.endDate = end.date
    }
    guard event.endDate >= event.startDate else { fail("the event would end before it starts") }
    if let name = options["calendar"] { event.calendar = calendar(named: name) }
    if let location = options["location"] { event.location = location }
    if let notes = options["notes"] { event.notes = notes }
    if let text = options["url"] {
        guard let url = URL(string: text), url.scheme != nil else { fail("unreadable --url \(text)") }
        event.url = url
    }
    if let text = options["alert"] {
        guard let minutes = Double(text), minutes >= 0 else { fail("--alert takes minutes before the start, like 15") }
        event.alarms = [EKAlarm(relativeOffset: -minutes * 60)]
    }
    guard event.calendar.allowsContentModifications else { fail("the calendar \(event.calendar.title) is read-only") }
}

func save(_ event: EKEvent) {
    do {
        try store.save(event, span: .thisEvent, commit: true)
    } catch {
        fail("could not save: \(error.localizedDescription)")
    }
}

// MARK: - Access

/// Full access, asked for once; macOS shows Blazer's name, since Blazer is
/// responsible for the processes it starts. Without anyone to answer, the
/// request never returns, hence the timeout.
func requestAccess() async {
    if EKEventStore.authorizationStatus(for: .event) == .fullAccess { return }
    let watchdog = Task {
        try? await Task.sleep(for: .seconds(60))
        if !Task.isCancelled { fail("calendar access wasn't answered within a minute: allow Blazer when macOS asks, then try again") }
    }
    let granted = (try? await store.requestFullAccessToEvents()) ?? false
    watchdog.cancel()
    if !granted { fail("no calendar access: turn on Blazer in System Settings ▸ Privacy & Security ▸ Calendars") }
}

// MARK: - Commands

let commands = ["calendars", "events", "add", "update", "delete"]
let arguments = CommandLine.arguments.dropFirst()
guard let command = arguments.first, commands.contains(command) else {
    fail("usage: BlazerCalendar \(commands.joined(separator: " | ")) [--option value …]")
}
let given = options(arguments.dropFirst())
await requestAccess()

switch command {
case "calendars":
    emit(store.calendars(for: .event).sorted { ($0.source.title, $0.title) < ($1.source.title, $1.title) }.map(describe))

case "events":
    let from = given["from"].map { when($0).date } ?? localCalendar.startOfDay(for: .now)
    let to = given["to"].map { when($0).date } ?? localCalendar.date(byAdding: .day, value: 1, to: from) ?? from
    guard to > from else { fail("--to must be after --from") }
    // EventKit quietly cuts longer ranges to their first four years.
    guard let limit = localCalendar.date(byAdding: .year, value: 4, to: from), to <= limit else { fail("at most four years at a time") }
    // nil searches every calendar.
    let predicate = store.predicateForEvents(withStart: from, end: to, calendars: given["calendar"].map { [calendar(named: $0)] })
    emit(store.events(matching: predicate).sorted { $0.startDate < $1.startDate }.map(describe))

case "add":
    guard given["title"]?.isEmpty == false, let start = given["start"] else { fail("add needs --title and --start") }
    guard let home = given["calendar"].map(calendar(named:)) ?? store.defaultCalendarForNewEvents else {
        fail("there is no default calendar: pass --calendar")
    }
    let event = EKEvent(eventStore: store)
    event.calendar = home
    event.startDate = when(start).date
    event.endDate = event.startDate.addingTimeInterval(3600) // an hour unless --end says otherwise
    apply(given, to: event)
    save(event)
    emit(describe(event))

case "update":
    let event = target(given)
    apply(given, to: event)
    save(event)
    emit(describe(event))

case "delete":
    let event = target(given)
    let removed = describe(event)
    do {
        try store.remove(event, span: .thisEvent, commit: true)
    } catch {
        fail("could not delete: \(error.localizedDescription)")
    }
    emit(["deleted": removed])

default:
    fail("unknown command \(command)") // unreachable: checked above
}
