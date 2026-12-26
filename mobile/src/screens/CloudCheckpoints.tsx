// The checkpoints of a cloud environment: its files as they were, under a
// name, to go back to or to start another environment from.
import { useRouter } from "expo-router";
import { useState } from "react";

import { usePhoneKeychain } from "../account/keychain";
import { type Checkpoint, checkpointLine, checkpointName, type CloudMachine, kept, MAX_CHECKPOINT_NAME, restoreQuestion } from "../lib/cloud";
import { ask, Button, Empty, Failed, Group, IconButton, Loading, Row, Sheet, toast } from "../ui";
import { CloudPage, Field, readCheckpoints, useAbout } from "./CloudEnvironment";
import type { Cloud } from "./CloudGroup";

export function CloudCheckpoints() {
  return <CloudPage title="Checkpoints">{(m, cloud) => <List m={m} cloud={cloud} />}</CloudPage>;
}

function List({ m, cloud }: { m: CloudMachine; cloud: Cloud }) {
  const router = useRouter();
  const keychain = usePhoneKeychain();
  const { answer, retry } = useAbout(m.label, readCheckpoints);
  // What runs now: an id with the words for it, or a save under "".
  const [busy, setBusy] = useState<{ id: string; says: string } | null>(null);
  const [menu, setMenu] = useState<Checkpoint | null>(null);
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");

  if (answer.k === "loading") return <Loading what="Reading its checkpoints" />;
  if (answer.k !== "done") return <Failed title="Its checkpoints didn't load" why={answer.why} onRetry={retry} />;
  if (!answer.value) return <Empty title="No checkpoints here" hint="Cloud environments on this server don't keep any." />;
  const list = answer.value;
  const full = kept(list) >= list.max;

  const run = async (id: string, says: string, change: Parameters<Cloud["act"]>[0]) => {
    setBusy({ id, says });
    const done = await cloud.act(change);
    setBusy(null);
    return done;
  };
  const save = async () => {
    const as = name.trim();
    if (!as || busy) return;
    setNaming(false);
    if (await run("", "Saving…", (c, t) => c.saveCheckpoint(t, m.label, as))) setName("");
  };
  // The menu closes first: a question cannot show over it on iOS.
  const restore = (c: Checkpoint) => {
    setMenu(null);
    const [title, note] = restoreQuestion(c, m);
    ask(title, note, [
      { text: "Cancel", style: "cancel" },
      { text: "Restore", onPress: () => void run(c.id, "Restoring…", (client, t) => client.restoreCheckpoint(t, m.label, c.id)) },
    ]);
  };
  const fork = async (c: Checkpoint) => {
    setMenu(null);
    let made = null as CloudMachine | null;
    await run(c.id, "Forking…", async (client, t) => {
      made = await client.forkCheckpoint(t, m.label, c.id);
    });
    if (!made) return;
    void keychain?.environment(made.label, true);
    toast(`Made ${made.name}`);
    router.push({ pathname: "/computers/[label]", params: { label: made.label } });
  };
  const remove = (c: Checkpoint) => {
    setMenu(null);
    ask(`Remove ${checkpointName(c)}?`, "Its files cannot be brought back.", [
      { text: "Cancel", style: "cancel" },
      { text: "Remove", style: "destructive", onPress: () => void run(c.id, "Removing…", (client, t) => client.removeCheckpoint(t, m.label, c.id)) },
    ]);
  };

  return (
    <>
      <Group label={`${kept(list)} of ${list.max} kept`}>
        {list.checkpoints.map((c) => (
          <Row
            key={c.id}
            title={checkpointName(c)}
            detail={busy?.id === c.id ? busy.says : checkpointLine(c)}
            trailing={<IconButton icon="more-horizontal" label={`Actions for ${checkpointName(c)}`} disabled={!!busy} onPress={() => setMenu(c)} />}
          />
        ))}
        <Row
          icon="add01"
          title={busy?.id === "" ? busy.says : "Save a checkpoint"}
          detail={busy?.id === "" ? "This can take a few minutes." : full ? "Remove one to keep another." : "Keeps the files as they are now, to go back to or to start another cloud environment from."}
          disabled={!!busy || full}
          onPress={() => setNaming(true)}
        />
      </Group>
      <Sheet open={!!menu} title={menu ? checkpointName(menu) : ""} onClose={() => setMenu(null)}>
        {menu ? (
          <Group>
            <Row icon="refresh01" title="Restore" detail={`Gives ${m.name} these files`} onPress={() => restore(menu)} />
            <Row icon="git-branch" title="Fork" detail="Makes a new cloud environment with these files" onPress={() => void fork(menu)} />
            <Row icon="delete02" title="Remove" danger onPress={() => remove(menu)} />
          </Group>
        ) : null}
      </Sheet>
      <Sheet open={naming} title="Save a checkpoint" onClose={() => setNaming(false)}>
        <Field label="Name this checkpoint" placeholder="Name this checkpoint" value={name} onChange={setName} onSubmit={() => void save()} maxLength={MAX_CHECKPOINT_NAME} />
        <Button label="Save" disabled={!name.trim()} onPress={() => void save()} />
      </Sheet>
    </>
  );
}
