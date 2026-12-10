// The app's entry. Android's notice task must be defined before anything
// else runs, also when the system starts the app without a screen to open a
// notice (src/push/task.android.ts).
import "./src/push/task";
import "expo-router/entry";
