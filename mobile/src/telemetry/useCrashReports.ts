// Crash reports at launch: the answer kept is applied, and the one question
// is asked once, after sign-in, until it has an answer.
import { useEffect } from "react";
import { Alert } from "react-native";

import { setCrashReports, startCrashReports, useCrashConsent } from "./crashReports";

export function useCrashReports(ask: boolean): void {
  const consent = useCrashConsent();
  useEffect(() => {
    void startCrashReports();
  }, []);
  useEffect(() => {
    if (!ask || consent !== null) return;
    Alert.alert(
      "Send crash reports?",
      "When Arakun crashes, it can send where in its code it happened, so we can fix it. Never your sessions, messages or code. Change it any time in Settings.",
      [
        { text: "Don't send", style: "cancel", onPress: () => void setCrashReports(false) },
        { text: "Send crash reports", onPress: () => void setCrashReports(true) },
      ],
    );
  }, [ask, consent]);
}
