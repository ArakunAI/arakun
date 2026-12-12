// The agent asks for a secret (`request_secret`): masked fields it never sees,
// with Save and Decline. What is typed goes to the computer, which keeps it and
// hands the agent a handle; it stays out of the transcript. The computer says
// whether this connection is encrypted (`private`); over plain http the card
// offers only Decline, so a secret never crosses the network in the clear. A
// port of the phone page's components/session/SecretCard.tsx.

import { useState } from "react";
import { Linking, Pressable, StyleSheet, TextInput, View } from "react-native";

import { textStyles, useTheme } from "../../theme";
import { Button, Card, Icon, Text } from "../../ui";
import { AskHead } from "./AskHead";

export interface SecretRequest {
  id: number;
  label: string;
  reason: string;
  url?: string | null;
  fields: { name: string; label: string }[];
  private: boolean;
}

export interface SecretCardProps {
  secret: SecretRequest;
  onSave: (values: string[]) => void;
  onDecline: () => void;
}

export const NOT_PRIVATE =
  "This connection is not encrypted, so the secret can't be sent over it. Decline, or answer from a device that reaches the computer through your account or Tailscale.";

export function SecretCard({ secret: r, onSave, onDecline }: SecretCardProps) {
  const theme = useTheme();
  const [values, setValues] = useState<string[]>(() => r.fields.map(() => ""));
  const [shown, setShown] = useState<boolean[]>(() => r.fields.map(() => false));
  const ready = r.private && values.every((v) => v.length > 0);
  const save = () => {
    if (!ready) return;
    const sent = values;
    setValues(r.fields.map(() => ""));
    onSave(sent);
  };
  // Only http(s) links: the computer checks, and so does the app.
  const url = r.url && /^https?:\/\//.test(r.url) ? r.url : null;
  const field = [
    textStyles.body,
    styles.grow,
    {
      color: theme.color.text,
      backgroundColor: theme.color.sunk,
      borderColor: theme.color.borderSubtle,
      borderRadius: theme.radius.md,
      borderWidth: StyleSheet.hairlineWidth,
      minHeight: theme.size.touch,
      paddingHorizontal: theme.space.lg,
    },
  ];

  const end = (
    <Text variant="caption" tone="textSubtle">
      Stays out of the transcript
    </Text>
  );
  return (
    <Card tone="needsYou">
      <AskHead label="Secret" end={end} />
      <View style={{ gap: theme.space.md, paddingTop: theme.space.xs }}>
        <Text variant="bodyStrong">{r.label}</Text>
        <Text tone="textMuted">{r.reason}</Text>
        {url ? (
          <Pressable accessibilityRole="link" accessibilityLabel={url} onPress={() => void Linking.openURL(url)} hitSlop={theme.space.md}>
            <Text variant="callout" tone="link" numberOfLines={1}>
              {url}
            </Text>
          </Pressable>
        ) : null}
        {r.private ? (
          r.fields.map((f, i) => (
            <View key={f.name} style={{ gap: theme.space.xs }}>
              <Text variant="caption" tone="textSubtle">
                {f.label}
              </Text>
              <View style={[styles.line, { gap: theme.space.md }]}>
                <TextInput
                  accessibilityLabel={f.label}
                  secureTextEntry={!shown[i]}
                  value={values[i]}
                  autoComplete="off"
                  autoCapitalize="none"
                  autoCorrect={false}
                  spellCheck={false}
                  returnKeyType={i === r.fields.length - 1 ? "send" : "next"}
                  onChangeText={(text) => setValues(values.map((v, k) => (k === i ? text : v)))}
                  onSubmitEditing={save}
                  style={field}
                />
                <Button
                  kind="ghost"
                  small
                  label={shown[i] ? "Hide" : "Show"}
                  accessibilityLabel={shown[i] ? `Hide ${f.label}` : `Show ${f.label}`}
                  onPress={() => setShown(shown.map((s, k) => (k === i ? !s : s)))}
                />
              </View>
            </View>
          ))
        ) : (
          <View
            accessible
            accessibilityRole="alert"
            style={[
              styles.line,
              { gap: theme.space.md, padding: theme.space.md, borderRadius: theme.radius.md, backgroundColor: theme.color.sunk },
            ]}
          >
            <Icon name="alert-circle" tone="attention" />
            <Text variant="callout" style={styles.grow}>
              {NOT_PRIVATE}
            </Text>
          </View>
        )}
      </View>
      <View style={[styles.line, { gap: theme.space.md, paddingTop: theme.space.md }]}>
        <Button kind="outline" label="Decline" onPress={onDecline} />
        {r.private ? (
          <View style={styles.grow}>
            <Button label="Save" disabled={!ready} onPress={save} />
          </View>
        ) : null}
      </View>
    </Card>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
