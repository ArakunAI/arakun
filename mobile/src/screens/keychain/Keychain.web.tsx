// The keychain's page in a browser. A browser is never one of the devices
// that can open it (see account/keychain.web.ts), so it only says so.
import { Empty } from "../../ui";
import { Page } from "./page";

export function KeychainScreen() {
  return (
    <Page title="Keychain">
      <Empty title="Open your keychain in the app" hint="Only the Arakun app on your computer or phone has the keys to it. This page cannot read your secrets." icon="square-lock02" />
    </Page>
  );
}
