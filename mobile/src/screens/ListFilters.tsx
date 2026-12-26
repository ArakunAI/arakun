// The row of filters over a list of sessions: what the list is narrowed to (a
// project, or a computer in the list of all of them), then which sessions of
// it show. It stays in place while the list under it scrolls.
import { useState } from "react";
import { ScrollView, View } from "react-native";

import type { Show } from "../lib/listPrefs";
import type { Scope } from "../lib/sessions";
import { useTheme } from "../theme";
import { Chip, Group, Row, Sheet } from "../ui";

const SHOWS: { show: Show; label: string }[] = [
  { show: "all", label: "All" },
  { show: "needs", label: "Needs you" },
  { show: "working", label: "Working" },
  { show: "done", label: "Done" },
];

export interface ListFiltersProps {
  /** What a scope is, as a sheet's title: "Projects". */
  title: string;
  /** The chip while none is picked: "All projects". */
  every: string;
  scopes: Scope[];
  /** The one picked; "" for every one. */
  scope: string;
  onScope: (name: string) => void;
  /** Which sessions show, how many each choice would list, and the change. Left out, in the sidebar, whose headings are the states. */
  states?: { show: Show; counts: Record<Show, number>; onShow: (show: Show) => void };
  /** In the sidebar, which has its own margins. */
  bar?: boolean;
}

/** What a scope holds, after its name: "17 · 2 need you". */
export function scopeLine(s: Scope): string {
  const waits = s.needs ? `${s.needs} ${s.needs === 1 ? "needs" : "need"} you` : s.working ? `${s.working} working` : "";
  return [String(s.count), waits].filter(Boolean).join(" · ");
}

export function ListFilters({ title, every, scopes, scope, onScope, states, bar }: ListFiltersProps) {
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  const pick = (name: string) => {
    setOpen(false);
    onScope(name);
  };
  return (
    <View>
      <ScrollView
        horizontal
        showsHorizontalScrollIndicator={false}
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={{ gap: theme.space.sm, paddingHorizontal: bar ? 0 : theme.space.xl, paddingVertical: bar ? 0 : theme.space.sm }}
      >
        {/* With one project there is nothing to pick. */}
        {scopes.length > 1 || scope ? <Chip name={title} label={scope || every} open={open} onPress={() => setOpen(true)} /> : null}
        {states ? (
          <View accessibilityRole="radiogroup" accessibilityLabel="Show" style={{ flexDirection: "row", gap: theme.space.sm }}>
            {SHOWS.map((c) => (
              <Chip key={c.show} name="Show" label={c.label} detail={String(states.counts[c.show])} selected={states.show === c.show} onPress={() => states.onShow(c.show)} />
            ))}
          </View>
        ) : null}
      </ScrollView>
      <Sheet open={open} title={title} onClose={() => setOpen(false)}>
        {open ? (
          <Group>
            <Row title={every} value={String(scopes.reduce((n, s) => n + s.count, 0))} selected={!scope} onPress={() => pick("")} />
            {scopes.map((s) => (
              <Row key={s.name} title={s.name} value={scopeLine(s)} selected={s.name === scope} onPress={() => pick(s.name)} />
            ))}
          </Group>
        ) : null}
      </Sheet>
    </View>
  );
}
