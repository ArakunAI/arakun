// The agent asks for a secret (`request_secret`): masked fields it never sees,
// with Save and Decline. What is typed goes to the computer, which keeps it and
// hands the agent a handle; it stays out of the transcript. The computer says
// whether this connection is encrypted (`private`); over plain http the card
// offers only Decline, so a secret never crosses the network in the clear. A
// port of the phone page's components/session/SecretCard.tsx.

import { useState } from "react";
import { StyleSheet, View } from "react-native";

import { useTheme } from "../../theme";
import { Button, Card, Icon, Text } from "../../ui";
import { Reason, type SecretCardProps, SecretHead, Values } from "./SecretParts";

export const NOT_PRIVATE =
  "This connection is not encrypted, so the secret can't be sent over it. Decline, or answer from a device that reaches the computer through your account or Tailscale.";

export function PlainSecretCard({ secret: r, onSave, onDecline }: SecretCardProps) {
  const theme = useTheme();
  const [values, setValues] = useState<string[]>(() => r.fields.map(() => ""));
  const ready = r.private && values.every((v) => v.length > 0);
  const save = () => {
    if (!ready) return;
    const sent = values;
    setValues(r.fields.map(() => ""));
    onSave(sent);
  };
  return (
    <Card tone="needsYou">
      <SecretHead />
      <View style={{ gap: theme.space.md, paddingTop: theme.space.xs }}>
        <Reason secret={r} />
        {r.private ? (
          <Values secret={r} values={values} onChange={setValues} onSubmit={save} />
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
