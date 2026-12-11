// The app's entry. Android's notice task must be defined before anything
// else runs, also when the system starts the app without a screen to open a
// notice (src/push/task.android.ts). On the web, an old page address becomes
// its path before the router reads it (src/account/followOldAddress.web.ts).
import "./src/push/task";
import "./src/account/followOldAddress";
import "expo-router/entry";
