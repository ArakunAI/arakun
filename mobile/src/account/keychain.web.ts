// A page is never one of the devices that can open the keychain: its host
// could send it other code, and a browser has no store only this app reads.
// So the page has no keychain, and none of the encryption is in its bundle.
import type { PhoneKeychain } from "./keychain";

export const onEnvironmentKeychain = (_read: () => void) => () => {};
export const useKeepUp = () => {};
export const usePhoneKeychain = (): PhoneKeychain | null => null;
