// What the two secret cards share: the one with the keychain
// (SecretCard.tsx) and the plain one (PlainSecretCard.tsx).
import { useState } from "react";
import { Linking, Pressable, StyleSheet, TextInput, View } from "react-native";

import { textStyles, useTheme } from "../../theme";
import { Button, Text } from "../../ui";
import { AskHead } from "./AskHead";

export interface SecretRequest {
  id: number;
  label: string;
  reason: string;
  url?: string | null;
  fields: { name: string; label: string }[];
  private: boolean;
  /** What the agent suggests for the keychain. An older computer sends neither. */
  variable?: string | null;
  hosts?: string[] | null;
}

export interface SecretCardProps {
  secret: SecretRequest;
  /** Answers the agent. False when it could not go out: the card stays. */
  onSave: (values: string[]) => boolean;
  onDecline: () => void;
  /** Whether the agent still waits, asked after work that took a while. */
  waits?: () => boolean;
}

export const SecretHead = () => (
  <AskHead
    label="Secret"
    end={
      <Text variant="caption" tone="textSubtle">
        Stays out of the transcript
      </Text>
    }
  />
);

/** What the agent asks for, why, and the page that makes it. */
export function Reason({ secret: r }: { secret: SecretRequest }) {
  const theme = useTheme();
  // Only http(s) links: the computer checks, and so does the app.
  const url = r.url && /^https?:\/\//.test(r.url) ? r.url : null;
  return (
    <>
      <Text variant="bodyStrong">{r.label}</Text>
      <Text tone="textMuted">{r.reason}</Text>
      {url ? (
        <Pressable accessibilityRole="link" accessibilityLabel={url} onPress={() => void Linking.openURL(url)} hitSlop={theme.space.md}>
          <Text variant="callout" tone="link" numberOfLines={1}>
            {url}
          </Text>
        </Pressable>
      ) : null}
    </>
  );
}

/** The look of a line to type in on the card. */
export function useFieldStyle() {
  const theme = useTheme();
  return [
    textStyles.body,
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
}

/** One masked line for each part of the secret, with Show. */
export function Values({ secret: r, values, onChange, onSubmit, editable }: { secret: SecretRequest; values: string[]; onChange: (values: string[]) => void; onSubmit: () => void; editable?: boolean }) {
  const theme = useTheme();
  const [shown, setShown] = useState<boolean[]>(() => r.fields.map(() => false));
  const field = [useFieldStyle(), styles.grow];
  return r.fields.map((f, i) => (
    <View key={f.name} style={{ gap: theme.space.xs }}>
      <Text variant="caption" tone="textSubtle">
        {f.label}
      </Text>
      <View style={[styles.line, { gap: theme.space.md }]}>
        <TextInput
          accessibilityLabel={f.label}
          secureTextEntry={!shown[i]}
          value={values[i]}
          editable={editable}
          autoComplete="off"
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          returnKeyType={i === r.fields.length - 1 ? "send" : "next"}
          onChangeText={(text) => onChange(values.map((v, k) => (k === i ? text : v)))}
          onSubmitEditing={onSubmit}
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
  ));
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
