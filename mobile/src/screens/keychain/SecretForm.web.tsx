// A browser cannot open the keychain (see account/keychain.web.ts), so there
// is no secret to edit: an address to one opens the keychain's page.
import { Redirect } from "expo-router";

export const SecretScreen = () => <Redirect href="/settings/keychain" />;
