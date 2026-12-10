// Pairing without an account, on the same network or over Tailscale: the
// QR code in Arakun's Phone tab, scanned with the camera, or its link pasted.
// It opens the computer's own page in the browser, which pairs there; this app
// reaches computers only by signing in.
import { CameraView, useCameraPermissions, type BarcodeScanningResult } from "expo-camera";
import { useRef, useState } from "react";
import { Linking, StyleSheet, TextInput, View } from "react-native";

import { textStyles, useTheme } from "../theme";
import { Button, Sheet, Text } from "../ui";
import { openPairing } from "./openPairing";

export function PairOnNetwork({ open, onClose }: { open: boolean; onClose: () => void }) {
  const theme = useTheme();
  const [permission, ask] = useCameraPermissions();
  const [pasted, setPasted] = useState("");
  // One code at a time: the camera keeps reporting it while it is in view.
  const busy = useRef(false);

  const take = (text: string) => {
    if (busy.current) return;
    busy.current = true;
    openPairing(text, () => {
      busy.current = false;
      onClose();
    });
  };

  let camera;
  if (!permission) camera = null;
  else if (permission.granted)
    camera = (
      <CameraView
        accessibilityLabel="Camera, scanning for the pairing code"
        style={{ height: theme.size.touch * 6, borderRadius: theme.radius.lg, overflow: "hidden" }}
        barcodeScannerSettings={{ barcodeTypes: ["qr"] }}
        onBarcodeScanned={open ? (r: BarcodeScanningResult) => take(r.data) : undefined}
      />
    );
  else if (permission.canAskAgain) camera = <Button label="Scan the code" onPress={() => void ask()} />;
  else
    camera = (
      <View style={{ gap: theme.space.sm }}>
        <Text variant="callout" tone="textMuted">
          The camera is off for Arakun. Turn it on in this phone&apos;s settings, or paste the link below.
        </Text>
        <Button label="Open settings" kind="outline" onPress={() => void Linking.openSettings()} />
      </View>
    );

  return (
    <Sheet open={open} title="Pair on this network" onClose={onClose}>
      <View style={{ gap: theme.space.lg }}>
        <Text variant="callout" tone="textMuted">
          Scan the code in Arakun&apos;s Phone tab on your computer. Its page opens in the browser, which pairs there, over the same Wi-Fi or Tailscale.
        </Text>
        {camera}
        <TextInput
          accessibilityLabel="Pairing link"
          placeholder="Or paste the link"
          placeholderTextColor={theme.color.textFaint}
          value={pasted}
          onChangeText={setPasted}
          autoCapitalize="none"
          autoCorrect={false}
          inputMode="url"
          style={[
            textStyles.body,
            styles.field,
            { color: theme.color.text, borderColor: theme.color.border, borderRadius: theme.radius.md, padding: theme.space.md },
          ]}
        />
        <Button label="Open" kind="outline" disabled={!pasted.trim()} onPress={() => take(pasted)} />
      </View>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  field: { borderWidth: StyleSheet.hairlineWidth },
});
