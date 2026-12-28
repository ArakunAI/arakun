// Every part of the kit in its states, for development: open /gallery. Later
// screens are made only of these parts, so this is where a change to one is
// seen first, in dark and light.

import { useState, type ReactNode } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { ArakunLive } from "../../modules/push/live";
import { textStyles, useTheme, type TextVariant } from "../theme";
import {
  Button,
  Card,
  Chip,
  Empty,
  Fab,
  Failed,
  Fold,
  Group,
  HoldButton,
  Icon,
  IconButton,
  Loading,
  Markdown,
  Mascot,
  OfflineBanner,
  Overlay,
  Row,
  Segments,
  Sheet,
  Status,
  Text,
  toast,
  SwitchRow,
  Toggle,
  type Mood,
  type SessionState,
} from "../ui";
import { ICONS, type IconName } from "../ui/icon-data";

const MOODS: Mood[] = ["idle", "thinking", "working", "waiting", "done", "error", "sleeping"];
const STATES: SessionState[] = ["working", "needsYou", "done", "failed"];

const SAMPLE = `## What changed

The login form now checks the **email** before it sends, and \`npm test\` passes.

- Added a check in \`auth.ts\`
- Kept the old error for _other_ failures

> Run it again after the next pull.

| File | Lines |
|---|---|
| auth.ts | 42 |
| form.tsx | 7 |

The code is in [the repository](https://github.com/ArakunAI/arakun).

\`\`\`sh
npm test -- auth
\`\`\``;

/**
 * A Live Activity that changes after 15 seconds, to lock the phone and see
 * that a sealed update opens there: iOS may keep more from it than from the
 * app. Only where the app has one.
 */
function LiveActivitySample() {
  if (!ArakunLive) return null;
  const live = ArakunLive;
  const start = async () => {
    const now = Math.floor(Date.now() / 1000);
    const session = { v: 1, id: "sample", title: "Fix the login redirect", since: now - 252 };
    try {
      if (!live.allowed()) return toast("Live Activities are off for Arakun in this phone's settings.");
      await live.tryOut(
        "studio",
        JSON.stringify({ ...session, at: now, status: "working", asks: "", working: 3, waiting: 0 }),
        JSON.stringify({ ...session, at: now + 15, status: "needs_input", asks: "Run: npm test", working: 2, waiting: 1 }),
        15,
      );
      toast("Lock the phone. It changes in 15 seconds.");
    } catch (e) {
      toast(`Could not start it: ${e instanceof Error ? e.message : String(e)}`);
    }
  };
  return (
    <Section title="Live Activity">
      <Button label="Start a Live Activity" kind="outline" onPress={() => void start()} />
      <Button label="End the Live Activity" kind="outline" onPress={() => void live.end()} />
    </Section>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.lg }}>
      <Text variant="eyebrow" accessibilityRole="header">
        {title}
      </Text>
      {children}
    </View>
  );
}

export default function Gallery() {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const [sheet, setSheet] = useState(false);
  const [on, setOn] = useState(true);
  const [overlay, setOverlay] = useState(false);
  const [keep, setKeep] = useState<"once" | "keychain">("once");
  const wrap = [styles.wrap, { gap: theme.space.md }];
  return (
    <ScrollView
      style={{ backgroundColor: theme.color.background }}
      contentContainerStyle={{
        paddingTop: insets.top + theme.space.xl,
        paddingBottom: insets.bottom + theme.space.xxxl,
        paddingHorizontal: theme.space.xl,
        gap: theme.space.xxxl,
      }}
    >
      <Text variant="largeTitle" accessibilityRole="header">
        Kit
      </Text>

      <Section title="Text">
        {(Object.keys(textStyles) as TextVariant[]).map((v) => (
          <Text key={v} variant={v}>
            {v}: Fix the login bug
          </Text>
        ))}
      </Section>

      <Section title="Buttons">
        <View style={wrap}>
          <Button label="New session" icon="add01" onPress={() => toast("New session")} />
          <Button label="Archive" kind="outline" onPress={() => toast("Archived", { label: "Undo", onPress: () => toast("Restored") })} />
          <Button label="Try again" kind="outline" onPress={() => toast("Try again")} />
          <Button label="Cancel" kind="ghost" onPress={() => toast("Cancel")} />
          <Button label="Remove" kind="danger" onPress={() => toast("Remove")} />
        </View>
        <View style={wrap}>
          <Button label="Copy" icon="copy01" small kind="outline" onPress={() => toast("Copied")} />
          <Button label="Send" disabled onPress={() => {}} />
          <Button label="Sending" busy onPress={() => {}} />
          <Button label="Retry" accessibilityLabel="Retry: run the tests" small kind="outline" onPress={() => toast("Retry")} />
          <IconButton icon="arrow-left01" label="Back" onPress={() => toast("Back")} />
          <IconButton icon="settings01" label="Settings" onPress={() => toast("Settings")} />
          <IconButton primary icon="arrow-up02" label="Send the message" onPress={() => toast("Sent")} />
          <IconButton primary icon="arrow-up02" label="Send the message, off" disabled onPress={() => {}} />
          <Fab icon="add01" label="New session" onPress={() => toast("New session")} onLongPress={() => toast("Held")} />
          <Fab icon="add01" label="New session, off" disabled onPress={() => {}} />
        </View>
      </Section>

      <Section title="Hold to allow">
        <View style={wrap}>
          <Button label="Deny" kind="outline" onPress={() => toast("Denied")} />
          <HoldButton onDone={() => toast("Allowed")} />
        </View>
      </Section>

      <Section title="Rows">
        <Group label="Computers">
          <Row title="Studio" detail="Connected" icon="computer" chevron onPress={() => toast("Studio")} />
          <Row title="Laptop" detail="Away since 14:02" icon="computer" trailing={<Status state="needsYou" />} />
          <Row title="Remove" icon="delete02" danger onPress={() => toast("Remove")} />
        </Group>
        <Group label="Agent">
          <Row title="Claude Code" selected onPress={() => toast("Claude Code")} />
          <Row title="Codex" selected={false} onPress={() => toast("Codex")} />
          <Row title="Devin" detail="Not on this computer" selected={false} disabled onPress={() => {}} />
        </Group>
        <Group label="Who">
          <Row title="Agent" value="Claude Code" chevron onPress={() => toast("Agent")} />
          <Row title="Model" value="Sonnet 5.5" chevron onPress={() => toast("Model")} />
        </Group>
        <View style={wrap}>
          <Chip name="Project" label="arakun" />
          <Chip name="Branch" label="env/brave-otter" onPress={() => toast("Branch")} />
          <Chip name="Agent" label="Claude Code" detail="Sonnet 5.5" open onPress={() => toast("Agent")} />
          <Chip name="Show" label="All" detail="41" selected onPress={() => toast("All")} />
          <Chip name="Show" label="Working" detail="3" selected={false} onPress={() => toast("Working")} />
        </View>
        <Group label="Notifications">
          <Toggle title="Turn finished" detail="When an agent is done and waits for you." icon="tick02" on={on} onChange={setOn} />
          <Toggle title="Something went wrong" on={false} disabled onChange={() => {}} />
          <SwitchRow title="Nightly tests" detail="Daily at 02:00" state="failed" line="Failed today 02:04" on={on} onChange={setOn} onPress={() => toast("Nightly tests")} />
        </Group>
        <View style={{ gap: theme.space.md }}>
          <Segments
            label="Keep it"
            options={[
              { key: "once", label: "Only this time" },
              { key: "keychain", label: "Keychain" },
            ]}
            value={keep}
            onChange={setKeep}
          />
          <Fold open={keep === "keychain"} gap={theme.space.md}>
            <Text variant="callout" tone="textSubtle">
              Agents in every project can ask for it, on all your devices.
            </Text>
          </Fold>
        </View>
        <Button label="Open a sheet" kind="outline" onPress={() => setSheet(true)} />
        <Sheet open={sheet} title="Account" onClose={() => setSheet(false)}>
          <Group>
            <Row title="Computers" icon="computer" chevron onPress={() => setSheet(false)} />
            <Row title="Plan limits" icon="gauge" chevron onPress={() => setSheet(false)} />
            <Row title="Settings" icon="settings01" chevron onPress={() => setSheet(false)} />
            <Row title="Reconnect" icon="refresh01" onPress={() => setSheet(false)} />
          </Group>
        </Sheet>
        <Button label="Open an overlay" kind="outline" onPress={() => setOverlay(true)} />
        <Overlay open={overlay} title="Table" detail="3 rows" onClose={() => setOverlay(false)}>
          <View style={{ padding: theme.space.xl }}>
            <Text>What opens over the whole screen: a table, a picture, an artifact.</Text>
          </View>
        </Overlay>
      </Section>

      <Section title="Cards and status">
        <Card tone="needsYou" onPress={() => toast("Opened")} label="Fix the login bug, Needs you, Run npm test?">
          <Text variant="bodyStrong">Fix the login bug</Text>
          <Status state="needsYou" detail="Run npm test?" />
        </Card>
        <Card>
          <Text variant="bodyStrong">Write the release notes</Text>
          <Status state="working" detail="2 min" />
        </Card>
        <View style={wrap}>
          {STATES.map((s) => (
            <Status key={s} state={s} />
          ))}
        </View>
      </Section>

      <Section title="States">
        <Card>
          <Empty title="No sessions yet" hint="Start one with the + button." action={{ label: "New session", onPress: () => toast("New session") }} />
        </Card>
        <Card>
          <Empty icon="search01" title={'No sessions match "billing"'} />
        </Card>
        <Card>
          <Loading what="Reading sessions" />
        </Card>
        <Card>
          <Failed
            title="Couldn't read the sessions"
            why="The computer did not answer in time."
            onRetry={() => toast("Try again")}
            details={"relay: timeout after 10 s\ncode 504"}
          />
        </Card>
        <OfflineBanner line="Offline since 14:02" note="What you see may be out of date." />
      </Section>

      <LiveActivitySample />

      <Section title="Markdown">
        <Card>
          <Markdown src={SAMPLE} onTable={() => toast("Open the table")} />
        </Card>
      </Section>

      <Section title="Raccoon">
        <View style={wrap}>
          {MOODS.map((m) => (
            <View key={m} style={[styles.center, { gap: theme.space.sm }]}>
              <Mascot mood={m} size={88} />
              <Text variant="caption" tone="textSubtle">
                {m}
              </Text>
            </View>
          ))}
          <View style={[styles.center, { gap: theme.space.sm }]}>
            <Mascot mood="waiting" size={40} />
            <Text variant="caption" tone="textSubtle">
              40 pt
            </Text>
          </View>
        </View>
      </Section>

      <Section title="Icons">
        <View style={wrap}>
          {(Object.keys(ICONS) as IconName[]).map((name) => (
            <Icon key={name} name={name} size={20} />
          ))}
        </View>
      </Section>
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  wrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
  center: { alignItems: "center" },
});
