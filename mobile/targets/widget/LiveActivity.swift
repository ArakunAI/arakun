import ActivityKit
import SwiftUI
import WidgetKit

// The Live Activity: the session that needs you, else the one that has worked
// longest, on the Lock Screen and in the Dynamic Island. The computer sends
// each change sealed; LiveUpdate.swift opens it here, as it draws, and says
// what it shows.

/// What the activity draws: the update, once opened, and whether it is still news.
struct LiveModel {
    let update: LiveUpdate?
    let computer: String
    let stale: Bool

    var url: URL { update.flatMap { WidgetModel.url(session: $0.session) } ?? WidgetModel.home }

    /// The session's mark. None when it is done, or when the computer went quiet.
    var mark: SessionStatus {
        guard !stale, let update else { return .idle }
        return SessionStatus(rawValue: update.status.rawValue) ?? .idle
    }

    var tone: Color {
        switch mark {
        case .needsInput: Palette.accent
        case .error: Palette.error
        case .working: Palette.link
        case .idle: Palette.textSubtle
        }
    }

    /// The thin edge iOS draws around the island on a dark screen. Its own when there is no state to show.
    var edge: Color? { mark == .idle ? nil : tone }
}

extension LiveModel {
    init(_ context: ActivityViewContext<ArakunLiveAttributes>) {
        self.init(update: LiveUpdate.open(context.state.e, keys: LiveKeyStore().load()), computer: context.attributes.computer, stale: context.isStale)
    }
}

/// The clock of a working turn, which the phone runs by itself.
struct LiveClock: View {
    let started: Date

    /// The most an activity lives.
    private static let most: TimeInterval = 8 * 60 * 60

    var body: some View {
        Text(timerInterval: started...started.addingTimeInterval(Self.most), countsDown: false)
            .monospacedDigit()
            .multilineTextAlignment(.trailing)
            .lineLimit(1)
    }
}

/// The title with its mark and time, and under it what the session does. The
/// title and what it asks are the person's own words: iOS hides them on a
/// locked phone, when the person has asked it to.
struct LiveSession: View {
    let model: LiveModel
    /// The island's expanded view has room for the others on a line of their own.
    var others = false

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            if let update = model.update {
                HStack(spacing: 8) {
                    if model.mark != .idle { Mark(status: model.mark) }
                    Text(update.name).font(.headline).foregroundStyle(Palette.text).lineLimit(1).privacySensitive()
                    Spacer(minLength: 4)
                    time(update)
                }
                line(update).font(.subheadline).lineLimit(1)
                if others, !model.stale, update.status != .working, let more = update.more {
                    Text(more).font(.subheadline).foregroundStyle(Palette.textSubtle).lineLimit(1)
                }
            } else {
                Text(LiveWords.closed).font(.subheadline).foregroundStyle(Palette.text)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func time(_ update: LiveUpdate) -> some View {
        if model.stale {
            EmptyView()
        } else if let started = update.started {
            LiveClock(started: started).font(.subheadline).foregroundStyle(model.tone).frame(maxWidth: 72)
        } else if update.status == .needsInput, !update.asks.isEmpty {
            // The line under it is the question, which does not say so itself.
            Text(LiveWords.needsYou).font(.subheadline.weight(.semibold)).foregroundStyle(model.tone).fixedSize()
        } else if let took = update.took {
            Text(took).font(.subheadline).monospacedDigit().foregroundStyle(Palette.textSubtle)
        }
    }

    @ViewBuilder private func line(_ update: LiveUpdate) -> some View {
        if model.stale {
            Text("No news from \(model.computer) since \(update.written, style: .time)").foregroundStyle(Palette.textSubtle)
        } else if update.status == .needsInput {
            Text(update.line).foregroundStyle(model.tone).privacySensitive()
        } else {
            Text(update.line).foregroundStyle(update.status == .error ? model.tone : Palette.textSubtle)
        }
    }
}

/// The raccoon alone, for the island's black. The brand's colors, never the
/// state's. Drawn at its own size (expo-target.config.js), so a tight island never shrinks it.
struct Raccoon: View {
    var body: some View { Image("raccoon").accessibilityHidden(true) }
}

/// The Lock Screen's card.
struct LiveCard: View {
    let model: LiveModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image("appIcon").accessibilityHidden(true)
                Text(LiveWords.app)
                Spacer()
                Text(model.computer).lineLimit(1)
            }
            .font(.caption.weight(.semibold))
            .foregroundStyle(Palette.textSubtle)
            LiveSession(model: model)
        }
        .padding(16)
    }
}

/// The right of the compact island: the clock, or the state in a word.
struct LiveShort: View {
    let model: LiveModel

    var body: some View {
        if model.stale || model.update == nil {
            EmptyView()
        } else if let update = model.update {
            Group {
                if let started = update.started {
                    LiveClock(started: started).frame(maxWidth: 56)
                } else {
                    switch update.status {
                    case .working: Text(LiveWords.working)
                    case .needsInput: Text(LiveWords.needsYou)
                    case .error: Text(LiveWords.failedShort)
                    case .idle: Text(LiveWords.done)
                    }
                }
            }
            .font(.caption.weight(.semibold))
            .foregroundStyle(model.tone)
        }
    }
}

/// The raccoon, which says the state to VoiceOver. Where nothing beside it
/// shows the state, it carries the session's mark in its corner.
struct LiveRaccoon: View {
    let model: LiveModel
    var marked = false

    var body: some View {
        Raccoon()
            .overlay(alignment: .bottomTrailing) {
                if marked, model.mark != .idle {
                    // A ring of the island's black keeps the mark clear of the fur.
                    Mark(status: model.mark).padding(1.5).background(.black, in: Circle()).offset(x: 3, y: 5)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.stale ? LiveWords.app : model.update?.line ?? LiveWords.app)
    }
}

struct SessionsLiveActivity: Widget {
    /// Keeps the first and last lines clear of the expanded island's round corners, which cut what is in them.
    private static let corner: CGFloat = 10

    var body: some WidgetConfiguration {
        ActivityConfiguration(for: ArakunLiveAttributes.self) { context in
            let model = LiveModel(context)
            LiveCard(model: model)
                .activityBackgroundTint(Palette.background)
                .activitySystemActionForegroundColor(Palette.text)
                .widgetURL(model.url)
        } dynamicIsland: { context in
            let model = LiveModel(context)
            // The island is black in light mode too.
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    HStack(spacing: 6) {
                        Raccoon()
                        Text(LiveWords.app).font(.caption.weight(.semibold)).foregroundStyle(Palette.text).lineLimit(1)
                    }
                    .padding(.leading, Self.corner)
                    .environment(\.colorScheme, .dark)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Text(model.computer)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(Palette.textSubtle)
                        .lineLimit(1)
                        .frame(maxHeight: .infinity)
                        .padding(.trailing, Self.corner)
                        .environment(\.colorScheme, .dark)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    LiveSession(model: model, others: true).padding(.horizontal, Self.corner).environment(\.colorScheme, .dark)
                }
            } compactLeading: {
                LiveRaccoon(model: model).environment(\.colorScheme, .dark)
            } compactTrailing: {
                LiveShort(model: model).environment(\.colorScheme, .dark)
            } minimal: {
                LiveRaccoon(model: model, marked: true).environment(\.colorScheme, .dark)
            }
            .widgetURL(model.url)
            .keylineTint(model.edge)
        }
    }
}
