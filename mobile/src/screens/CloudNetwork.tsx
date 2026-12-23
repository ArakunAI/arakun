// The hosts a cloud environment may reach: any, or only the ones listed here
// and the few that always work.
import { useState } from "react";
import { View } from "react-native";

import type { CloudMachine, Hosts } from "../lib/cloud";
import { useTheme } from "../theme";
import { Button, Empty, Failed, Group, Loading, Row, Text, Toggle } from "../ui";
import { CloudPage, Field, readHosts, useAbout } from "./CloudEnvironment";
import type { Cloud } from "./CloudGroup";

export function CloudNetwork() {
  return <CloudPage title="Network">{(m, cloud) => <Network m={m} cloud={cloud} />}</CloudPage>;
}

function Network({ m, cloud }: { m: CloudMachine; cloud: Cloud }) {
  const theme = useTheme();
  const { answer, retry } = useAbout(m.label, readHosts);
  // What the service answered to the last change made here: newer than what was
  // read, so a second change right after starts from it.
  const [now, setNow] = useState<Hosts | null>(null);
  // The list from before the switch went off, to put back when it goes on again.
  const [before, setBefore] = useState<string[]>([]);
  const [host, setHost] = useState("");
  const [busy, setBusy] = useState(false);

  if (answer.k === "loading") return <Loading what="Reading its hosts" />;
  if (answer.k !== "done") return <Failed title="Its hosts didn't load" why={answer.why} onRetry={retry} />;
  if (!answer.value) return <Empty title="No list of hosts here" hint="Cloud environments on this server reach any website." />;
  const { hosts } = now ?? answer.value;

  const change = async (next: string[] | null) => {
    setBusy(true);
    const done = await cloud.act(async (c, t) => setNow(await c.setCloudHosts(t, m.label, next)));
    // Refused: what the service has now is read again.
    if (!done) setNow(null);
    setBusy(false);
    return done;
  };
  const turn = async (on: boolean) => {
    const was = hosts;
    if ((await change(on ? before : null)) && !on) setBefore(was ?? []);
  };
  const add = async () => {
    const typed = host.trim().toLowerCase();
    if (!typed || !hosts || busy) return;
    if (hosts.includes(typed) || (await change([...hosts, typed]))) setHost("");
  };

  return (
    <>
      <Group>
        <Toggle title="Only these hosts" detail={hosts ? "Agents get an error at any other host." : "Off: agents reach any website."} on={!!hosts} onChange={(on) => void turn(on)} disabled={busy} />
        {(hosts ?? []).map((h) => (
          <Row key={h} title={h} trailing={<Button label="Remove" accessibilityLabel={`Remove ${h}`} kind="ghost" small disabled={busy} onPress={() => void change(hosts!.filter((x) => x !== h))} />} />
        ))}
      </Group>
      {hosts ? (
        <View style={{ gap: theme.space.lg }}>
          <Field label="Add a host" placeholder="example.com or *.example.com" value={host} onChange={setHost} onSubmit={() => void add()} inputMode="url" maxLength={253} editable={!busy} />
          <Button label="Add" kind="outline" disabled={busy || !host.trim()} onPress={() => void add()} />
          <Text variant="callout" tone="textSubtle">
            {"GitHub, npm and the agents' own services always work."}
          </Text>
        </View>
      ) : null}
    </>
  );
}
