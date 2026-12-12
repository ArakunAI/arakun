// The encryption and the relay link on the native app, as the page's
// src/lib/protocol.ts sets them up. Hermes has neither WebCrypto nor
// `crypto.getRandomValues`: the random bytes come from the system through
// expo-crypto, and the rest from subtle.ts. `./random` is imported first, so
// it runs before relay.js, which makes random bytes as it loads.
import "./random";
import "../lib/protocol";

import { installSubtle } from "../lib/subtle";

installSubtle();
