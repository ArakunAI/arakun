// The app's entry. Android's notice task must be defined before anything
// else runs, also when the system starts the app without a screen to open a
// notice (src/push/task.android.ts); the watch's commands likewise, when one
// wakes the app (src/watch/start.ts). The widgets' feed starts here too
// (src/widgets/start.ts), and the Live Activity (src/live/start.ts). On the web, an old page address becomes
// its path before the router reads it (src/account/followOldAddress.web.ts).
import "./src/push/task";
import "./src/watch/start";
import "./src/widgets/start";
import "./src/live/start";
import "./src/account/followOldAddress";
import "expo-router/entry";
