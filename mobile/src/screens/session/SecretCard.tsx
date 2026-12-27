// The card on which an agent asks for a secret, with the person's keychain:
// keep what is typed there, or use one it has. This phone saves with its own
// keychain and then answers as the plain card does, so an older Arakun on the
// computer works too. An agent in a cloud environment gets the placeholder of
// a kept secret, never its value. The page in a browser has SecretCard.web.tsx.
import { useRouter } from "expo-router";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { AccessibilityInfo, Keyboard, Pressable, ScrollView, StyleSheet, TextInput, useWindowDimensions, View, type ScrollViewInstance, type TextInputProps } from "react-native";

import { type PhoneKeychain, useKeychainReads, useKeychainView, usePhoneKeychain } from "../../account/keychain";
import { match, nameRoom, plan, type Typed, UNTOUCHED, usable } from "../../lib/keychain/card";
import type { Entry } from "../../lib/keychain/contents";
import { newId } from "../../lib/keychain/crypto";
import { useTheme } from "../../theme";
import { Button, Card, Fold, Group, Icon, Segments, Text, toast, Toggle, type PressState } from "../../ui";
import { Problem } from "../keychain/page";
import { found, worksIn } from "../keychain/words";
import { SearchField } from "../SearchField";
import { NOT_KEPT, NOW_KEPT, onceLine, replaceLine, whereLine } from "./keychainWords";
import { PlainSecretCard } from "./PlainSecretCard";
import { Reason, type SecretCardProps, SecretHead, useFieldStyle, Values } from "./SecretParts";
import { type Stand, useStand } from "./useStand";

const SOURCES = [
  { key: "keychain", label: "Keychain" },
  { key: "value", label: "Value" },
] as const;
const KEEPS = [
  { key: "once", label: "Only this time" },
  { key: "keychain", label: "Keychain" },
] as const;

/** From this many secrets the list has a search box, as in Settings › Keychain. */
const SEARCH_FROM = 10;
/** The least the card shows of itself above a keyboard, in points. */
const LEAST = 160;

export function SecretCard(props: SecretCardProps) {
  return props.secret.private ? <WithKeychain {...props} /> : <PlainSecretCard {...props} />;
}

function WithKeychain(props: SecretCardProps) {
  const { secret: r, onDecline } = props;
  const theme = useTheme();
  const router = useRouter();
  const keychain = usePhoneKeychain();
  const view = useKeychainView(keychain);
  useKeychainReads(keychain, view.state?.k === "waiting" ? 3_000 : 15_000);
  const { stand, contents, cloud, machines } = useStand(keychain, view);
  const scroll = useFollow();

  const [ids] = useState(() => r.fields.map(() => newId()));
  const [typed, setTyped] = useState<Typed>(() => ({ ...UNTOUCHED, values: r.fields.map(() => "") }));
  const [source, setSource] = useState<"keychain" | "value" | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [keep, setKeep] = useState<"once" | "keychain">("once");
  // Whether Change is open; null leaves it to what is typed.
  const [more, setMore] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState("");
  // The newest answer to give, also for work that began some renders ago.
  const latest = useRef(props);
  useLayoutEffect(() => {
    latest.current = props;
  });

  const label = cloud?.label ?? null;
  const mine = contents && r.fields.length === 1 ? usable(contents, label) : [];
  const fits = match(mine, r);
  const from = mine.length > 0 && (source ?? (fits ? "keychain" : "value")) === "keychain";
  const pick = mine.find((s) => s.id === picked) ?? (picked ? undefined : fits);

  const p = plan(r, typed, ids, contents, !!cloud);
  const kept = !from && keep === "keychain";
  const usableNow = stand.k === "open" || stand.k === "none";
  // Where a replaced secret works stays, so one that does not reach the agent is no help.
  const elsewhere = cloud && contents ? p.replaces.find((s) => !usable(contents, cloud.label).includes(s)) : undefined;
  const replaces = p.replaces.length > 0;
  const allReplaced = p.replaces.length === r.fields.length;
  const open = more ?? (p.cloud && !p.known);
  const filled = typed.values.every((v) => v.length > 0);
  const ready = !busy && (from ? !!pick : filled && (!kept || (usableNow && !elsewhere)));

  const change = (part: Partial<Typed>) => setTyped({ ...typed, ...part });
  const type = (values: string[]) => {
    // Typing has begun: a match that comes now does not take the field away.
    setSource("value");
    if (plan(r, { ...typed, values }, ids, contents, !!cloud).known !== p.known) setMore(null);
    change({ values });
  };

  const give = (answers: string[], after: string): boolean => {
    const { waits, onSave } = latest.current;
    if (waits && !waits()) {
      toast(after ? `The agent no longer asks for it. ${after}` : "The agent no longer asks for it.");
      return true;
    }
    return onSave(answers);
  };
  const work = async (what: (k: PhoneKeychain) => Promise<void>) => {
    if (!keychain) return;
    setBusy(true);
    setFailed("");
    try {
      await what(keychain);
    } catch (e) {
      setFailed(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const handOver = (s: Entry) => {
    if (!cloud) return void give([s.value], "");
    void work(async (k) => void give(await k.placeholders([s.id], cloud.label), ""));
  };
  const save = () => {
    if (!ready) return;
    if (from) return handOver(pick!);
    if (!kept) return void (give(typed.values, "") && change({ values: r.fields.map(() => "") }));
    void work(async (k) => {
      const making = stand.k === "none";
      if (making) await k.make();
      const { answers, clash } = await k.saveFor(p.drafts, label);
      if (clash) toast(`Another device changed ${p.name.trim()} at the same time. What you saved replaced it.`);
      if (!give(answers, NOW_KEPT)) setFailed(NOT_KEPT);
      // The agent goes on meanwhile: the code waits there until it is written down.
      if (making) router.push("/settings/keychain");
    });
  };

  const gap = theme.space.md;
  const said = kept && stand.k !== "open" ? stand.say : kept && elsewhere ? `Your keychain has a secret named ${elsewhere.name}, and ${cloud!.name} does not get it. Give this one another name.` : "";
  useSaid(said);
  const wait = "Saving…";
  const main = from ? "Use it" : kept && stand.k === "none" ? "Make it and save" : kept && replaces ? "Replace" : "Save";

  return (
    <Card tone="needsYou">
      <SecretHead />
      <ScrollView {...scroll.props} keyboardShouldPersistTaps="handled" contentContainerStyle={{ gap, paddingVertical: theme.space.xs }}>
        <Reason secret={r} />
        <Fold open={mine.length > 0} gap={gap}>
          <Segments label="Where it comes from" options={SOURCES} value={from ? "keychain" : "value"} onChange={(s) => scroll.follow(() => setSource(s))} disabled={busy} />
        </Fold>
        <Fold open={from} gap={gap}>
          <Picks secrets={mine} first={fits} picked={pick?.id} onPick={setPicked} where={(s) => s.hosts.join(", ") || worksIn(s, machines)} disabled={busy} />
          <Line>Only this session gets it, for this.</Line>
        </Fold>
        <Fold open={!from} gap={gap}>
          <Values secret={r} values={typed.values} onChange={type} onSubmit={save} editable={!busy} />
          <Line>Keep it</Line>
          <Segments label="Keep it" options={KEEPS} value={keep} onChange={(k) => scroll.follow(() => setKeep(k))} disabled={busy} />
          <Line>{keep === "once" ? onceLine(p.known) : "Agents in every project can ask for it, on all your devices."}</Line>
        </Fold>
        <Fold open={!!said} gap={gap}>
          <Note stand={stand} say={said} />
        </Fold>
        <Fold open={kept && usableNow} gap={gap}>
          <Labelled label="Name">
            <Input label="Name" value={p.name} onChangeText={(name) => change({ name })} maxLength={nameRoom(r)} editable={!busy} onSubmitEditing={save} />
          </Labelled>
        </Fold>
        <Fold open={kept && usableNow && replaces && !elsewhere} gap={gap}>
          <Box>
            <Text variant="callout">{replaceLine(p.replaces.map((s) => s.name))}</Text>
          </Box>
        </Fold>
        <Fold open={kept && usableNow && !allReplaced} gap={gap}>
          <View style={[styles.wrap, { gap: theme.space.xs }]}>
            <Line>{whereLine(p.cloud, p.hosts)}</Line>
            {/* Without a host there is nothing to fold away: it has to be filled in. */}
            {open && p.cloud && !p.hosts.trim() ? null : <Link label={open ? "Less" : "Change"} name={open ? "Less" : "Change where it works"} expanded={open} onPress={() => scroll.follow(() => setMore(!open))} />}
          </View>
        </Fold>
        <Fold open={kept && usableNow && !allReplaced && open} gap={gap}>
          {cloud ? null : (
            <Group>
              <Toggle title="Use it in cloud environments too" on={p.cloud} onChange={(on) => scroll.follow(() => (setMore(true), change({ cloud: on })))} disabled={busy} />
            </Group>
          )}
          <Fold open={p.cloud} gap={gap}>
            <Labelled label="Works at these hosts">
              <Input label="Works at these hosts" placeholder="api.example.com" inputMode="url" value={p.hosts} onChangeText={(hosts) => change({ hosts })} editable={!busy} onSubmitEditing={save} />
            </Labelled>
            <Fold open={p.suggested.length > 0} gap={gap}>
              <View style={[styles.wrap, { gap: theme.space.xs }]}>
                <Line>{`The agent suggests ${p.suggested.join(", ")}`}</Line>
                <Link label="Use" name={`Use ${p.suggested.join(", ")}`} onPress={() => change({ hosts: [p.hosts.trim(), ...p.suggested].filter(Boolean).join(", ") })} />
              </View>
            </Fold>
            {r.fields.map((f, i) => {
              const called = r.fields.length > 1 ? `Variable (${f.label})` : "Variable";
              return (
                <Labelled key={f.name} label={called}>
                  <Input label={called} placeholder="STRIPE_API_KEY" autoCapitalize="characters" value={p.variables[i]} onChangeText={(v) => change({ variables: { ...typed.variables, [i]: v } })} editable={!busy} onSubmitEditing={save} />
                </Labelled>
              );
            })}
            <Line>Agents in cloud environments cannot read it. They can use it at these hosts only.</Line>
          </Fold>
        </Fold>
        <Fold open={!!view.code && !busy} gap={gap}>
          <Box>
            <Text variant="callout">Arakun made your keychain. Its recovery code waits for you to write it down.</Text>
            <Button label="Open Keychain" kind="outline" small onPress={() => router.push("/settings/keychain")} />
          </Box>
        </Fold>
        {failed ? <Problem why={failed} /> : null}
      </ScrollView>
      <View style={[styles.line, { gap, paddingTop: theme.space.md }]}>
        <Button kind="outline" label="Decline" disabled={busy} onPress={onDecline} />
        <View style={styles.grow}>
          <Button label={busy && !from ? wait : main} busy={busy} disabled={!ready} onPress={save} />
        </View>
      </View>
    </Card>
  );
}

/** Says `words` to a screen reader when they come or change. */
function useSaid(words: string) {
  useEffect(() => {
    if (words) AccessibilityInfo.announceForAccessibility(words);
  }, [words]);
}

/**
 * The room the card has over the message box and the keyboard, past which it
 * scrolls. After `follow` the end stays in view while rows unfold there.
 */
function useFollow() {
  const { motion } = useTheme();
  const { height } = useWindowDimensions();
  const [keys, setKeys] = useState(0);
  const view = useRef<ScrollViewInstance>(null);
  const until = useRef(0);
  useEffect(() => {
    const on = Keyboard.addListener("keyboardDidShow", (e) => setKeys(e.endCoordinates.height));
    const off = Keyboard.addListener("keyboardDidHide", () => setKeys(0));
    return () => {
      on.remove();
      off.remove();
    };
  }, []);
  return {
    follow: (act: () => void) => {
      until.current = Date.now() + motion.base * 2;
      act();
    },
    props: {
      ref: view,
      style: { maxHeight: Math.max(LEAST, (height - keys) * (keys ? 0.4 : 0.5)) },
      onContentSizeChange: () => {
        if (Date.now() < until.current) view.current?.scrollToEnd({ animated: false });
      },
    },
  };
}

function Line({ children }: { children: ReactNode }) {
  return (
    <Text variant="callout" tone="textSubtle" style={styles.shrink}>
      {children}
    </Text>
  );
}

function Labelled({ label, children }: { label: string; children: ReactNode }) {
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.xs }}>
      <Text variant="caption" tone="textSubtle">
        {label}
      </Text>
      {children}
    </View>
  );
}

function Input({ label, ...rest }: { label: string } & TextInputProps) {
  const theme = useTheme();
  return <TextInput accessibilityLabel={label} placeholderTextColor={theme.color.textFaint} autoCorrect={false} autoCapitalize="none" spellCheck={false} {...rest} style={useFieldStyle()} />;
}

function Link({ label, name, expanded, onPress }: { label: string; name: string; expanded?: boolean; onPress: () => void }) {
  const theme = useTheme();
  return (
    <Pressable accessibilityRole="button" accessibilityLabel={name} accessibilityState={expanded === undefined ? undefined : { expanded }} onPress={onPress} hitSlop={theme.space.lg}>
      <Text variant="buttonSmall" tone="link">
        {label}
      </Text>
    </Pressable>
  );
}

function Box({ children }: { children: ReactNode }) {
  const theme = useTheme();
  return <View style={[styles.box, { gap: theme.space.md, padding: theme.space.lg, borderRadius: theme.radius.md, borderColor: theme.color.borderSubtle, backgroundColor: theme.color.sunk }]}>{children}</View>;
}

/** Why the keychain cannot take it now, and the button that helps. */
function Note({ stand, say }: { stand: Stand; say: string }) {
  const go = stand.k === "stuck" ? stand.go : undefined;
  return (
    <Box>
      <Text variant="callout">{say}</Text>
      {go ? <Button label={go.label} kind="outline" small onPress={go.act} /> : null}
    </Box>
  );
}

/** The secrets that work where the agent is, the one that fits first. */
function Picks({ secrets, first, picked, onPick, where, disabled }: { secrets: Entry[]; first?: Entry; picked?: string; onPick: (id: string) => void; where: (s: Entry) => string; disabled: boolean }) {
  const theme = useTheme();
  const [query, setQuery] = useState("");
  const list = found({ secrets }, query);
  const shown = first && list.includes(first) ? [first, ...list.filter((s) => s !== first)] : list;
  return (
    <View style={{ gap: theme.space.sm }}>
      {secrets.length >= SEARCH_FROM ? <SearchField bar label="Search secrets" value={query} onChange={setQuery} /> : null}
      <View accessibilityRole="radiogroup" accessibilityLabel="Secrets in your keychain" style={{ gap: theme.space.sm }}>
        {shown.map((s) => {
          const on = s.id === picked;
          return (
            <Pressable
              key={s.id}
              accessibilityRole="radio"
              accessibilityLabel={`${s.name}, ${where(s)}`}
              accessibilityState={{ checked: on, disabled }}
              disabled={disabled}
              onPress={() => onPick(s.id)}
              style={({ pressed, hovered }: PressState) => [
                styles.line,
                styles.box,
                {
                  gap: theme.space.md,
                  minHeight: theme.size.touch,
                  paddingVertical: theme.space.sm,
                  paddingHorizontal: theme.space.lg,
                  borderRadius: theme.radius.md,
                  borderColor: on ? theme.color.accent : theme.color.border,
                  backgroundColor: on ? theme.color.fillSelected : pressed || hovered ? theme.color.fillHover : theme.color.raised,
                },
              ]}
            >
              <Icon name={on ? "circle-dot" : "circle"} tone={on ? "accentInk" : "textFaint"} />
              <View style={styles.grow}>
                <Text variant="bodyStrong">{s.name}</Text>
                <Text variant="callout" tone="textSubtle">
                  {where(s)}
                </Text>
              </View>
            </Pressable>
          );
        })}
        {shown.length ? null : <Line>{`No secret matches “${query.trim()}”`}</Line>}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  wrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
  shrink: { flexShrink: 1 },
  box: { borderWidth: StyleSheet.hairlineWidth },
});
