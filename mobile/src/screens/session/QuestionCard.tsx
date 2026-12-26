// The agent's questionnaire, one question at a time ("1 of 3"), with Skip and
// Next or Answer always in reach under it. Each question has its options (one
// or several, as it allows) and a line for an answer in your own words. Picks
// and typed words live in this card's state until it is sent; the parent keys
// it by the question's id, so a state message does not reset them. A port of
// the phone page's components/session/QuestionCard.tsx.

import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, TextInput, useWindowDimensions, View } from "react-native";

import { textStyles, useTheme } from "../../theme";
import { Button, Card, Icon, Text, type PressState } from "../../ui";
import { AskHead } from "./AskHead";
import { useArmed } from "./armed";

export interface Question {
  tool_call_id: string;
  questions: { question: string; topic?: string; options: string[]; multi?: boolean }[];
}

export interface QuestionCardProps {
  question: Question;
  onAnswer: (answers: string[]) => void;
  onSkip: () => void;
}

function Choice({ label, on, multi, onPress }: { label: string; on: boolean; multi?: boolean; onPress: () => void }) {
  const theme = useTheme();
  return (
    <Pressable
      accessibilityRole={multi ? "checkbox" : "radio"}
      accessibilityLabel={label}
      accessibilityState={{ checked: on }}
      onPress={onPress}
      style={({ pressed, hovered }: PressState) => [
        styles.line,
        {
          gap: theme.space.md,
          minHeight: theme.size.touch,
          paddingHorizontal: theme.space.lg,
          borderRadius: theme.radius.md,
          borderWidth: StyleSheet.hairlineWidth,
          borderColor: on ? theme.color.accent : theme.color.border,
          backgroundColor: on ? theme.color.fillSelected : pressed ? theme.color.fillHover : hovered ? theme.color.fillSelected : theme.color.raised,
        },
      ]}
    >
      <Icon name={on ? (multi ? "tick02" : "circle-dot") : multi ? "square" : "circle"} tone={on ? "accentInk" : "textFaint"} />
      <Text style={styles.grow}>{label}</Text>
    </Pressable>
  );
}

export function QuestionCard({ question: q, onAnswer, onSkip }: QuestionCardProps) {
  const theme = useTheme();
  const { height } = useWindowDimensions();
  const total = q.questions.length;
  const [picked, setPicked] = useState<number[][]>(() => q.questions.map(() => []));
  const [typed, setTyped] = useState<string[]>(() => q.questions.map(() => ""));
  const [folded, setFolded] = useState(false);
  const [page, setPage] = useState(0);
  const [skipArmed, tapSkip] = useArmed(3000);

  const i = Math.min(page, total - 1);
  const qq = q.questions[i];
  const last = i === total - 1;
  const answerOf = (k: number) => {
    const parts = (picked[k] ?? []).map((o) => q.questions[k].options[o]);
    const own = (typed[k] ?? "").trim();
    if (own) parts.push(own);
    return parts.join(", ");
  };
  const answers = () => q.questions.map((_, k) => answerOf(k));
  const ready = last ? answers().every((a) => a.length > 0) : answerOf(i).length > 0;

  const pick = (j: number) => {
    const mine = picked[i];
    const at = mine.indexOf(j);
    const next = qq.multi ? (at >= 0 ? mine.filter((x) => x !== j) : [...mine, j]) : at >= 0 ? [] : [j];
    setPicked(picked.map((p, k) => (k === i ? next : p)));
  };
  const go = () => {
    if (!ready) return;
    if (!last) setPage(i + 1);
    else onAnswer(answers());
  };

  const count =
    total > 1 ? (
      <Text variant="caption" tone="textSubtle">
        {i + 1} of {total}
      </Text>
    ) : null;
  return (
    <Card tone="needsYou">
      <AskHead label="Question" peek={qq.question} end={count} folded={folded} onFold={() => setFolded(!folded)} />
      {folded ? null : (
        <>
          {/* Long options scroll here, so the answers under them stay in reach. */}
          <ScrollView style={{ maxHeight: height * 0.4 }} contentContainerStyle={{ gap: theme.space.md, paddingVertical: theme.space.xs }} keyboardShouldPersistTaps="handled">
            {qq.topic && total > 1 ? <Text variant="eyebrow">{qq.topic}</Text> : null}
            <Text variant="bodyStrong">{qq.question}</Text>
            {qq.multi ? (
              <Text variant="caption" tone="textSubtle">
                Pick any that apply
              </Text>
            ) : null}
            <View accessibilityRole={qq.multi ? undefined : "radiogroup"} style={{ gap: theme.space.sm }}>
              {qq.options.map((o, j) => (
                <Choice key={j} label={o} multi={qq.multi} on={picked[i].includes(j)} onPress={() => pick(j)} />
              ))}
            </View>
            <TextInput
              accessibilityLabel="Or answer in your own words"
              placeholder="Or answer in your own words"
              placeholderTextColor={theme.color.textFaint}
              value={typed[i]}
              autoComplete="off"
              returnKeyType={last ? "send" : "next"}
              submitBehavior="submit"
              onChangeText={(text) => setTyped(typed.map((t, k) => (k === i ? text : t)))}
              onSubmitEditing={go}
              style={[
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
              ]}
            />
          </ScrollView>
          <View style={[styles.line, { gap: theme.space.md, paddingTop: theme.space.md }]}>
            {/* Skipping drops the whole questionnaire, so it asks to be sure. */}
            <Button kind="outline" label={skipArmed ? "Skip all?" : "Skip"} onPress={() => tapSkip() && onSkip()} />
            {i > 0 ? <Button kind="outline" label="Back" onPress={() => setPage(i - 1)} /> : null}
            <View style={styles.grow}>
              <Button label={last ? "Answer" : "Next question"} disabled={!ready} onPress={go} />
            </View>
          </View>
        </>
      )}
    </Card>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
