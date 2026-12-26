// The screens the page shows before any other, when the server that served it
// is not one to sign in to (account/way.web.ts): an old relay host that moved,
// one that did not answer, and pairing with the computer's own server.
import { useRouter } from "expo-router";
import { useEffect, useState, type ReactNode } from "react";
import { Linking, ScrollView, StyleSheet, TextInput, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import { setPaired } from "../account/paired";
import { RELAY } from "../lib/globals";
import { pair } from "../lib/pair";
import { nextFatalWait, pairMessage, setPairMessage } from "../lib/start";
import { textStyles, useTheme } from "../theme";
import { Button, Mascot, Text } from "../ui";

/** The raccoon, a title, what it means, and what to do. */
function Page({ title, children }: { title: string; children: ReactNode }) {
  const theme = useTheme();
  return (
    <SafeAreaView style={styles.page}>
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={[styles.column, { padding: theme.space.xl, gap: theme.space.lg }]}>
        <View style={styles.center}>
          <Mascot mood="idle" size={96} decorative />
        </View>
        <Text variant="title" accessibilityRole="header" style={styles.center}>
          {title}
        </Text>
        {children}
        <Text variant="caption" tone="textFaint" style={styles.center}>
          {location.hostname}
        </Text>
      </ScrollView>
    </SafeAreaView>
  );
}

/** An old relay host, `<label>.<base>`, from before sign-in. */
export function Moved() {
  const host = RELAY.accountHost();
  return (
    <Page title="This address has moved">
      <Text variant="body" tone="textMuted" style={styles.center}>
        {RELAY.sentence("update")}
      </Text>
      <Button label={`Open ${host}`} onPress={() => void Linking.openURL(`https://${host}/`)} />
    </Page>
  );
}

/**
 * The server failed before saying which way in this is. It asks again by
 * itself, a little later each time; Try again starts over at once.
 */
export function CannotConnect() {
  const { retry } = useAccount();
  useEffect(() => {
    const timer = setTimeout(retry, nextFatalWait());
    return () => clearTimeout(timer);
  }, [retry]);
  return (
    <Page title="Cannot connect">
      <Text variant="body" tone="textMuted" style={styles.center}>
        {RELAY.unreachable()}
      </Text>
      {/* Starting over checks everything again; nothing is trusted on the way. */}
      <Button label="Try again" onPress={() => location.reload()} />
    </Page>
  );
}

/** The computer's own server: a code from Arakun's Phone panel, traded for a token. */
export function PairCode() {
  const theme = useTheme();
  const router = useRouter();
  const [code, setCode] = useState("");
  const [pairing, setPairing] = useState(false);
  const [error, setError] = useState(pairMessage);
  const account = useAccount();

  const submit = async () => {
    if (code.length !== 6 || pairing) return;
    setPairing(true);
    setError("");
    const done = await pair(code);
    setPairing(false);
    if (!done.ok) return setError(done.error);
    setPairMessage("");
    setPaired(true);
    router.replace("/");
  };

  return (
    <Page title="Pair this browser">
      <Text variant="body" tone="textMuted" style={styles.center}>
        In Arakun, open Phone and press Pair a phone. Type the code it shows, or scan it with a phone.
      </Text>
      <TextInput
        accessibilityLabel="Pairing code"
        placeholder="000000"
        placeholderTextColor={theme.color.textFaint}
        inputMode="numeric"
        autoComplete="one-time-code"
        maxLength={6}
        autoFocus
        editable={!pairing}
        value={code}
        onChangeText={(t) => setCode(t.replace(/\D/g, "").slice(0, 6))}
        onSubmitEditing={() => void submit()}
        style={[
          textStyles.title,
          styles.code,
          {
            color: theme.color.text,
            backgroundColor: theme.color.raised,
            borderColor: theme.color.borderSubtle,
            borderRadius: theme.radius.lg,
            minHeight: theme.size.touch,
          },
        ]}
      />
      <Button label="Pair" busy={pairing} disabled={pairing || code.length !== 6} onPress={() => void submit()} />
      {error ? (
        <Text variant="callout" tone="error" accessibilityRole="alert" style={styles.center}>
          {error}
        </Text>
      ) : null}
      <Text variant="caption" tone="textFaint" style={styles.center}>
        This browser gets a key of its own; the computer can revoke it at any time.
      </Text>
      {/* `npm run web` serves this page with no computer behind it. */}
      {__DEV__ ? (
        <Button
          label="Look around with sample sessions"
          kind="ghost"
          small
          onPress={() => {
            account.setDemo(true);
            router.replace("/");
          }}
        />
      ) : null}
    </Page>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  column: { alignItems: "stretch", maxWidth: 480, width: "100%", alignSelf: "center" },
  center: { textAlign: "center", alignSelf: "center" },
  code: { borderWidth: StyleSheet.hairlineWidth, textAlign: "center", letterSpacing: 8 },
});
