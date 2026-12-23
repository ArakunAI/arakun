import SwiftUI
import WidgetKit

// The app keeps the list in the App Group it shares with this target
// (modules/widgets) and reloads these when it changes; a notice does the same
// with the app closed (modules/push, WidgetPatch.swift). They never refresh on
// their own. WidgetModel.swift says what they show.

/// The App Group and the key the list is kept under (modules/widgets and
/// modules/push name them too; modules/groups.test.ts holds them to one name).
private let group = "group.com.arakun.ios"
private let key = "snapshot"

struct Sessions: TimelineEntry {
    let date: Date
    let model: WidgetModel
}

struct SessionsProvider: TimelineProvider {
    func placeholder(in context: Context) -> Sessions { Sessions(date: .now, model: WidgetModel(nil)) }

    func getSnapshot(in context: Context, completion: @escaping (Sessions) -> Void) {
        completion(read())
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<Sessions>) -> Void) {
        completion(Timeline(entries: [read()], policy: .never))
    }

    private func read() -> Sessions {
        Sessions(date: .now, model: WidgetModel(json: UserDefaults(suiteName: group)?.string(forKey: key)))
    }
}

/// design/tokens.json's colors, light and dark, which expo-target.config.js makes color sets of.
enum Palette {
    static let background = Color("background")
    static let text = Color("text")
    static let textSubtle = Color("textSubtle")
    static let border = Color("border")
    static let error = Color("error")
    static let link = Color("link")
    static let accent = Color("accent")
}

/// A session's mark, as the app draws it: an amber dot needs you, a red one failed, a blue ring works, none when done.
struct Mark: View {
    let status: SessionStatus

    var body: some View {
        Group {
            switch status {
            case .needsInput: Circle().fill(Palette.accent)
            case .error: Circle().fill(Palette.error)
            case .working: Circle().strokeBorder(Palette.link, lineWidth: 1.5)
            case .idle: Color.clear
            }
        }
        .frame(width: 8, height: 8)
        .accessibilityHidden(true)
    }
}

/// The app's name and the computer's, above a Home Screen widget.
private struct Header: View {
    let model: WidgetModel
    /// The medium widget has room for the count beside the name.
    var count = false

    var body: some View {
        HStack {
            Text(count && model.waiting > 0 ? "\(WidgetWords.app) · \(model.headline)" : WidgetWords.app)
            Spacer()
            if let computer = model.computer { Text(computer) }
        }
        .font(.caption2.weight(.bold))
        .textCase(.uppercase)
        .foregroundStyle(Palette.textSubtle)
        .lineLimit(1)
    }
}

/// How old the list is: it counts up by itself between the app's updates.
private struct Age: View {
    let model: WidgetModel

    var body: some View {
        Text("Updated \(model.updated, style: .relative) ago")
            .font(.caption)
            .foregroundStyle(Palette.textSubtle)
            .lineLimit(1)
    }
}

/// Small: the number that needs you, the first session and what it asks.
struct SmallView: View {
    let model: WidgetModel

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Header(model: model)
            if model.signedOut {
                Spacer(minLength: 0)
                Text(WidgetWords.signInHere).font(.subheadline.weight(.semibold)).foregroundStyle(Palette.text)
            } else {
                Text("\(model.count)")
                    .font(.system(size: 34, weight: .semibold))
                    .foregroundStyle(model.waiting > 0 ? Palette.accent : Palette.link)
                Text(model.countLabel).font(.caption).foregroundStyle(Palette.textSubtle)
                Spacer(minLength: 0)
                Text(model.title).font(.subheadline.weight(.semibold)).foregroundStyle(Palette.text).lineLimit(1)
                if model.first != nil, let detail = model.detail {
                    Text(detail).font(.caption).foregroundStyle(Palette.accent).lineLimit(1)
                } else {
                    Age(model: model)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .accessibilityElement(children: .combine)
    }
}

/// Medium: three sessions, each a link to itself.
struct MediumView: View {
    let model: WidgetModel

    private static let most = 3

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Header(model: model, count: true).padding(.bottom, 6)
            if model.signedOut {
                Spacer(minLength: 0)
                Text(WidgetWords.signInHere).font(.subheadline.weight(.semibold)).foregroundStyle(Palette.text)
                Spacer(minLength: 0)
            } else if model.rows.isEmpty {
                Spacer(minLength: 0)
                Text(model.title).font(.subheadline.weight(.semibold)).foregroundStyle(Palette.text)
                Age(model: model)
                Spacer(minLength: 0)
            } else {
                ForEach(model.rows.prefix(Self.most)) { row in
                    Divider().overlay(Palette.border)
                    Link(destination: WidgetModel.url(session: row.id) ?? WidgetModel.home) { RowView(row: row) }
                }
                Spacer(minLength: 0)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

private struct RowView: View {
    let row: WatchRow

    var body: some View {
        HStack(spacing: 7) {
            Mark(status: row.status)
            Text(row.title.isEmpty ? WidgetWords.untitled : row.title)
                .font(.subheadline.weight(.medium))
                .foregroundStyle(Palette.text)
                .lineLimit(1)
            Spacer(minLength: 4)
            if let note = note(for: row) {
                Text(note.text)
                    .font(.caption)
                    .foregroundStyle(note.tone == .asks ? Palette.accent : note.tone == .failed ? Palette.error : Palette.textSubtle)
                    .lineLimit(1)
                    .layoutPriority(-1)
            }
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}

/// The Lock Screen's shapes. A title and what a session asks are the
/// person's own words and code: iOS hides them while the phone is locked,
/// when the person has asked it to.
struct LockView: View {
    @Environment(\.widgetFamily) private var family
    let model: WidgetModel

    var body: some View {
        switch family {
        case .accessoryInline:
            Text(model.signedOut ? WidgetWords.signInHere : model.inline)
        case .accessoryCircular:
            ZStack {
                AccessoryWidgetBackground()
                Text("\(model.count)").font(.title2.weight(.semibold))
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.signedOut ? WidgetWords.signInHere : model.inline)
        default:
            VStack(alignment: .leading, spacing: 1) {
                Text(model.signedOut ? WidgetWords.signInHere : model.title).font(.headline).lineLimit(1).privacySensitive()
                if let detail = model.detail { Text(detail).lineLimit(1).privacySensitive() }
                if let more = model.more { Text(more).foregroundStyle(.secondary).lineLimit(1) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .combine)
        }
    }
}

struct HomeEntryView: View {
    @Environment(\.widgetFamily) private var family
    let model: WidgetModel

    var body: some View {
        switch family {
        case .systemMedium: MediumView(model: model)
        default: SmallView(model: model)
        }
    }
}

struct SessionsWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "ArakunSessions", provider: SessionsProvider()) { entry in
            HomeEntryView(model: entry.model)
                .containerBackground(Palette.background, for: .widget)
                // The small widget is one link; the medium one's rows are links of their own.
                .widgetURL(entry.model.url)
        }
        .configurationDisplayName(WidgetWords.app)
        .description(WidgetWords.listDescription)
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct LockWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "ArakunWaiting", provider: SessionsProvider()) { entry in
            LockView(model: entry.model)
                .containerBackground(.clear, for: .widget)
                .widgetURL(entry.model.url)
        }
        .configurationDisplayName(WidgetWords.app)
        .description(WidgetWords.description)
        .supportedFamilies([.accessoryInline, .accessoryCircular, .accessoryRectangular])
    }
}

@main
struct ArakunHomeWidgets: WidgetBundle {
    var body: some Widget {
        SessionsWidget()
        LockWidget()
        SessionsLiveActivity()
    }
}
