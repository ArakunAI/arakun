// The + for a new session, floating at the bottom right of the list. A tap
// asks which project (straight on with only one) and opens the quick sheet
// there; a hold opens a menu of the places, to start in one of them or reach
// the full form. One sheet holds all three, so they change in place.

import { useRouter } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { StyleSheet, TextInput, View } from "react-native";

import { ago } from "../lib/format";
import { useLink } from "../lib/link";
import type { Place } from "../lib/model";
import { AGENTS, agentName, branchOf, currentSetting, formAt, lastPlace, placeFor, projectList, useStartForm, type StartForm } from "../lib/places";
import { textStyles, useTheme } from "../theme";
import { Button, Fab, Group, Loading, Row, Sheet, Text } from "../ui";
import { carryForm, Choices, useOnStarted } from "./start";

type Layer = null | { kind: "menu" } | { kind: "pick" } | { kind: "quick"; form: StartForm; n: number };

const agentOf = (p: Place) => agentName(p.agent || AGENTS[0][0]);

function Tiles({ onPick }: { onPick: (project: string) => void }) {
  const places = useLink((s) => s.places);
  const inbox = useLink((s) => s.inbox);
  return (
    <>
      <Text variant="callout" tone="textSubtle">
        Which project?
      </Text>
      <Group>
        {projectList(places, inbox).map((g) => (
          <Row
            key={g.name}
            title={g.name}
            detail={g.working ? `${g.working} working` : `${g.updated ? ago(g.updated) : "no sessions yet"}${g.places.length > 1 ? ` · ${g.places.length} branches` : ""}`}
            chevron
            onPress={() => onPick(g.name)}
          />
        ))}
      </Group>
    </>
  );
}

function Menu({ onQuick, onFull }: { onQuick: (p: Place) => void; onFull: () => void }) {
  const places = useLink((s) => s.places);
  const inbox = useLink((s) => s.inbox);
  const shown = projectList(places, inbox)
    .slice(0, 6)
    .map((g) => placeFor(places, g.name))
    .filter((p): p is Place => !!p);
  return (
    <Group>
      {shown.map((p) => (
        <Row key={p.path} title={`New in ${p.project}`} detail={`${branchOf(p)} · ${agentOf(p)}`} onPress={() => onQuick(p)} />
      ))}
      <Row title="More options" detail="Agent, model and reasoning" icon="preference-horizontal" onPress={onFull} />
    </Group>
  );
}

// What to do, with where and with whom already set: the place used last, its
// agent, and the model it would start with.
function Quick({ init, onProjects, onMore }: { init: StartForm; onProjects: () => void; onMore: (f: StartForm) => void }) {
  const theme = useTheme();
  const places = useLink((s) => s.places);
  const { form, options, agents, sent, waking, canSend, setPlace, setAgent, setText, pick, start } = useStartForm(init, { needLink: true });
  const [open, setOpen] = useState<"place" | "agent" | null>(null);
  const place = places.find((p) => p.path === form.path);
  const branches = place ? places.filter((p) => p.project === place.project) : [];
  const others = places.length > branches.length;
  const model = currentSetting(options, form.picked, "modelId");
  const effort = currentSetting(options, form.picked, "reasoningEffort");
  const toggle = (k: "place" | "agent") => setOpen(open === k ? null : k);

  return (
    <>
      <Group>
        <Row title="Project" detail={place?.project ?? ""} chevron={others} onPress={others ? onProjects : undefined} />
        <Row title="Branch" detail={place ? branchOf(place) : ""} chevron={branches.length > 1} onPress={branches.length > 1 ? () => toggle("place") : undefined} />
        <Row title="Agent" detail={[agentName(form.agent), model, effort].filter(Boolean).join(" · ")} chevron onPress={() => toggle("agent")} />
      </Group>
      {open === "place" ? (
        <Group label="Branch">
          {branches.map((p) => (
            <Row
              key={p.path}
              title={branchOf(p)}
              detail={agentOf(p)}
              selected={p.path === form.path}
              onPress={() => {
                setPlace(p.path);
                setOpen(null);
              }}
            />
          ))}
        </Group>
      ) : null}
      {open === "agent" ? (
        <>
          <Group label="Agent">
            {agents.map(([k, label]) => (
              <Row key={k} title={label} selected={k === form.agent} onPress={() => setAgent(k)} />
            ))}
          </Group>
          {options ? options.map((set) => <Choices key={set.key} set={set} picked={form.picked[set.key]} onPick={pick} />) : <Loading what="Reading models" />}
        </>
      ) : null}
      <TextInput
        accessibilityLabel="First message"
        placeholder={`What should ${agentName(form.agent)} do?`}
        placeholderTextColor={theme.color.textFaint}
        value={form.text}
        onChangeText={setText}
        multiline
        autoFocus
        textAlignVertical="top"
        style={[
          textStyles.body,
          styles.field,
          {
            color: theme.color.text,
            backgroundColor: theme.color.raised,
            borderColor: theme.color.borderSubtle,
            borderRadius: theme.radius.lg,
            padding: theme.space.lg,
            minHeight: theme.size.touch * 2,
          },
        ]}
      />
      <View style={[styles.bar, { gap: theme.space.md }]}>
        <Button label="More options" kind="ghost" onPress={() => onMore(form)} />
        <View style={styles.grow} />
        <Button label={waking ? "Waking…" : "Start"} busy={sent} disabled={!canSend} onPress={start} />
      </View>
    </>
  );
}

/** The floating + at the bottom right of the list, off while no computer is connected or can be woken. */
export function PlusButton() {
  const router = useRouter();
  const places = useLink((s) => s.places);
  const inbox = useLink((s) => s.inbox);
  // A cloud environment asleep wakes for the start.
  const reachable = useLink((s) => s.connected || (s.wakes && s.pcOffline !== null));
  const [layer, setLayer] = useState<Layer>(null);
  const count = useRef(0);
  const canStart = reachable && places.length > 0;

  const close = useCallback(() => setLayer(null), []);
  // The quick sheet's start began: the session shows over the list.
  const opened = useCallback(
    (path: string) => {
      setLayer(null);
      router.push(path);
    },
    [router],
  );
  useOnStarted(layer?.kind === "quick", opened);

  const quick = (place?: Place) => {
    const p = place || lastPlace(places);
    if (p && reachable) setLayer({ kind: "quick", form: formAt(p), n: ++count.current });
  };
  const pickProject = () => {
    if (!canStart) return;
    const projects = projectList(places, inbox);
    if (projects.length === 1) quick(placeFor(places, projects[0].name));
    else setLayer({ kind: "pick" });
  };
  const full = (form: StartForm | null) => {
    setLayer(null);
    carryForm(form);
    router.push("/new");
  };

  let body = null;
  if (layer?.kind === "pick")
    body = (
      <Tiles
        onPick={(project) => {
          const p = placeFor(places, project);
          if (p) setLayer({ kind: "quick", form: formAt(p), n: ++count.current });
        }}
      />
    );
  else if (layer?.kind === "menu") body = <Menu onQuick={(p) => quick(p)} onFull={() => full(null)} />;
  else if (layer?.kind === "quick") body = <Quick key={layer.n} init={layer.form} onProjects={() => setLayer({ kind: "pick" })} onMore={full} />;

  return (
    <>
      <Fab icon="add01" label="New session" disabled={!canStart} onPress={pickProject} onLongPress={() => canStart && setLayer({ kind: "menu" })} />
      <Sheet open={layer !== null} title="New session" onClose={close}>
        {body}
      </Sheet>
    </>
  );
}

const styles = StyleSheet.create({
  field: { borderWidth: StyleSheet.hairlineWidth },
  bar: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1 },
});
