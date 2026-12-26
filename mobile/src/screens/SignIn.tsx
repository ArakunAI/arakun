// The way in: GitHub or a code mailed to the address. The native app runs
// GitHub's device flow (account/useSignIn.ts); the page goes through its own
// host and its cookie (useSignIn.web.ts), so it never shows the code step.
import { useRouter } from "expo-router";
import { useState } from "react";
import { Linking, ScrollView, StyleSheet, TextInput, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import type { AccountSession } from "../account/session";
import { useSignIn } from "../account/useSignIn";
import { HERE } from "../lib/here";
import { textStyles, useTheme } from "../theme";
import { Button, Mascot, Text } from "../ui";
import { PairOnNetwork } from "./PairOnNetwork";

function Field(props: React.ComponentProps<typeof TextInput>) {
  const theme = useTheme();
  return (
    <TextInput
      placeholderTextColor={theme.color.textFaint}
      {...props}
      style={[
        textStyles.body,
        styles.field,
        {
          color: theme.color.text,
          backgroundColor: theme.color.raised,
          borderColor: theme.color.borderSubtle,
          borderRadius: theme.radius.lg,
          paddingHorizontal: theme.space.lg,
          minHeight: theme.size.touch,
        },
      ]}
    />
  );
}

function Steps({ session }: { session: AccountSession }) {
  const theme = useTheme();
  const router = useRouter();
  const account = useAccount();
  const signedIn = () => {
    account.changed();
    router.replace("/computers");
  };
  const { step, error, github, cancel, mail, verify } = useSignIn(session, signedIn);
  const [email, setEmail] = useState("");
  const [code, setCode] = useState("");
  const said = error ? (
    <Text variant="callout" tone="error" accessibilityRole="alert">
      {error}
    </Text>
  ) : null;

  if (step.k === "code") {
    const { userCode, verificationUri } = step.code;
    return (
      <View style={{ gap: theme.space.lg }}>
        <Text variant="callout">Enter this code on GitHub:</Text>
        <Text variant="largeTitle" selectable accessibilityLabel={`Code ${userCode.split("").join(" ")}`}>
          {userCode}
        </Text>
        <Button label="Open GitHub" icon="github" onPress={() => void Linking.openURL(verificationUri)} />
        <Text variant="callout" tone="textMuted">
          Waiting for GitHub…
        </Text>
        <Button label="Cancel" kind="outline" onPress={cancel} />
      </View>
    );
  }

  if (step.k === "mailed") {
    return (
      <View style={{ gap: theme.space.lg }}>
        <Text variant="callout">We sent a six-digit code to {step.address}. Type it here.</Text>
        <Field
          accessibilityLabel="Code"
          placeholder="123456"
          inputMode="numeric"
          autoComplete="one-time-code"
          textContentType="oneTimeCode"
          maxLength={7}
          autoFocus
          value={code}
          onChangeText={setCode}
          onSubmitEditing={() => void verify(code)}
        />
        <Button label="Sign in" busy={step.busy} disabled={step.busy || code.replace(/\s/g, "").length !== 6} onPress={() => void verify(code)} />
        {said}
        <View style={[styles.links, { gap: theme.space.md }]}>
          <Button label="Send a new code" kind="ghost" small disabled={step.busy} onPress={() => void mail(step.address)} />
          <Button
            label="Use another address"
            kind="ghost"
            small
            disabled={step.busy}
            onPress={() => {
              setCode("");
              cancel();
            }}
          />
        </View>
      </View>
    );
  }

  const busy = step.k !== "idle";
  return (
    <View style={{ gap: theme.space.lg }}>
      <Text variant="callout" tone="textMuted">
        Use the account you use in Arakun on your computer: GitHub, or a code we email you.
      </Text>
      <Button label="Sign in with GitHub" icon="github" busy={step.k === "asking" || step.k === "finishing"} disabled={busy} onPress={() => void github()} />
      {said}
      <Text variant="caption" tone="textFaint" style={styles.center}>
        or with your email
      </Text>
      <Field
        accessibilityLabel="Email address"
        placeholder="you@example.com"
        inputMode="email"
        autoComplete="email"
        textContentType="emailAddress"
        autoCapitalize="none"
        autoCorrect={false}
        value={email}
        onChangeText={setEmail}
        onSubmitEditing={() => void mail(email)}
      />
      <Button label="Email me a code" kind="outline" busy={step.k === "mailing"} disabled={busy || !email.trim()} onPress={() => void mail(email)} />
      <Text variant="caption" tone="textFaint">
        No account yet? Either way makes one.
      </Text>
    </View>
  );
}

export function SignIn() {
  const theme = useTheme();
  const router = useRouter();
  const account = useAccount();
  const [pairing, setPairing] = useState(false);
  return (
    <SafeAreaView style={styles.page}>
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: theme.space.xl, gap: theme.space.xxl }}>
        <View style={[styles.center, { gap: theme.space.md, paddingTop: theme.space.xxl }]}>
          <Mascot mood="idle" size={96} decorative />
          <Text variant="largeTitle" accessibilityRole="header">
            Arakun
          </Text>
          <Text variant="body" tone="textMuted" style={styles.centerText}>
            {`Your coding sessions, ${HERE}.`}
          </Text>
        </View>
        {account.session ? <Steps session={account.session} /> : null}
        <Text variant="caption" tone="textFaint" style={styles.centerText}>
          End to end encrypted. The relay only passes bytes along.
        </Text>
        {/* Without an account: the computer's own page pairs the browser. */}
        <Button label="Pair on this network" kind="ghost" small onPress={() => setPairing(true)} />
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
      </ScrollView>
      <PairOnNetwork open={pairing} onClose={() => setPairing(false)} />
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  field: { borderWidth: StyleSheet.hairlineWidth },
  center: { alignItems: "center", alignSelf: "center" },
  centerText: { textAlign: "center" },
  links: { flexDirection: "row", flexWrap: "wrap", justifyContent: "center" },
});
