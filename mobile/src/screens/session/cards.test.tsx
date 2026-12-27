import { act, fireEvent, render, screen } from "@testing-library/react-native";

import { tokens } from "../../theme";
import { lastToast, toast } from "../../ui";
import { SideContext } from "../pane";
import { type Permission, PermissionCard } from "./PermissionCard";
import { type Question, QuestionCard } from "./QuestionCard";
import { NOT_PRIVATE } from "./PlainSecretCard";
import { SecretCard } from "./SecretCard.web";
import type { SecretRequest } from "./SecretParts";

// The scenarios of phone/src/components/session/{PermissionCard,QuestionCard,SecretCard}.test.tsx.
// The page's Enter, Space and focus handling of Hold to allow is the web's;
// the kit's HoldButton tests its two presses for a keyboard and a screen reader.

const button = (name: string | RegExp) => screen.getByRole("button", { name });

describe("PermissionCard", () => {
  const permission: Permission = {
    tool_call_id: "t1",
    title: "rm -rf build",
    options: [
      { id: "allow", name: "Allow", kind: "allow_once" },
      { id: "always", name: "Always allow", kind: "allow_always" },
      { id: "deny", name: "Deny", kind: "reject_once" },
    ],
  };
  beforeEach(() => {
    jest.useFakeTimers();
    toast("");
  });
  afterEach(() => jest.useRealTimers());

  const hold = () => button("Hold to allow, or press twice");
  const wait = (ms: number) => act(async () => void jest.advanceTimersByTime(ms));

  it("does not allow when the finger lifts before the hold is over", async () => {
    const onAnswer = jest.fn();
    await render(<PermissionCard permission={permission} onAnswer={onAnswer} />);
    await fireEvent(hold(), "pressIn");
    await wait(tokens.motion.hold - 1);
    await fireEvent(hold(), "pressOut");
    await wait(1000);
    expect(onAnswer).not.toHaveBeenCalled();
  });

  it("allows once after the hold", async () => {
    const onAnswer = jest.fn();
    await render(<PermissionCard permission={permission} onAnswer={onAnswer} />);
    const b = hold();
    await fireEvent(b, "pressIn");
    await wait(tokens.motion.hold);
    await fireEvent(b, "pressOut");
    await fireEvent(b, "press", { nativeEvent: {} });
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer).toHaveBeenCalledWith("allow");
    expect(lastToast()).toBe("");
  });

  it("says to hold on a plain tap", async () => {
    const onAnswer = jest.fn();
    await render(<PermissionCard permission={permission} onAnswer={onAnswer} />);
    await fireEvent(hold(), "pressIn");
    await fireEvent(hold(), "pressOut");
    await fireEvent(hold(), "press", { nativeEvent: {} });
    expect(lastToast()).toBe("Hold to allow");
    expect(screen.queryByText("Press again to allow")).toBeNull();
    expect(onAnswer).not.toHaveBeenCalled();
  });

  it("asks a screen reader's activation to confirm", async () => {
    const onAnswer = jest.fn();
    await render(<PermissionCard permission={permission} onAnswer={onAnswer} />);
    const activate = { nativeEvent: { actionName: "activate" } };
    await fireEvent(hold(), "accessibilityAction", activate);
    expect(onAnswer).not.toHaveBeenCalled();
    await fireEvent(button("Press again to allow"), "accessibilityAction", activate);
    expect(onAnswer).toHaveBeenCalledWith("allow");
  });

  it("answers Always allow only on a second tap within 3000 ms", async () => {
    const onAnswer = jest.fn();
    await render(<PermissionCard permission={permission} onAnswer={onAnswer} />);
    await fireEvent.press(button("Always allow"));
    expect(onAnswer).not.toHaveBeenCalled();
    await wait(2999);
    await fireEvent.press(button("Press again to always allow"));
    expect(onAnswer).toHaveBeenCalledWith("always");
  });

  it("only arms Always allow again after 3001 ms", async () => {
    const onAnswer = jest.fn();
    await render(<PermissionCard permission={permission} onAnswer={onAnswer} />);
    await fireEvent.press(button("Always allow"));
    await wait(3001);
    await fireEvent.press(button("Always allow"));
    expect(onAnswer).not.toHaveBeenCalled();
    expect(button("Press again to always allow")).toBeTruthy();
  });

  it("puts Always allow next to the other answers beside the sidebar, still for two presses", async () => {
    const onAnswer = jest.fn();
    await render(
      <SideContext.Provider value>
        <PermissionCard permission={permission} onAnswer={onAnswer} />
      </SideContext.Provider>,
    );
    await fireEvent.press(button("Always allow, for the rest of this session, press twice"));
    expect(onAnswer).not.toHaveBeenCalled();
    await fireEvent.press(button("Press again to always allow"));
    expect(onAnswer).toHaveBeenCalledWith("always");
  });

  it("denies on a plain tap, with Deny before Allow", async () => {
    const onAnswer = jest.fn();
    await render(<PermissionCard permission={permission} onAnswer={onAnswer} />);
    const names = screen.getAllByRole("button").map((b) => b.props.accessibilityLabel);
    expect(names.indexOf("Deny")).toBeLessThan(names.indexOf("Hold to allow, or press twice"));
    await fireEvent.press(button("Deny"));
    expect(onAnswer).toHaveBeenCalledWith("deny");
  });

  it("says where it runs and which files it would touch, and folds to its header", async () => {
    const tool = { type: "tool", id: "t1", kind: "edit", diffs: [{ path: "src/a.rs" }, { path: "docs\\b.md" }] };
    await render(<PermissionCard permission={permission} place="arakun" tool={tool} onAnswer={jest.fn()} />);
    expect(screen.getByText("arakun · a.rs · b.md")).toBeTruthy();
    expect(screen.getByText("edit")).toBeTruthy();
    const head = button("Asks permission: rm -rf build");
    expect(head).toBeExpanded();
    await fireEvent.press(head);
    expect(screen.queryByRole("button", { name: "Deny" })).toBeNull();
    expect(button("Asks permission: rm -rf build")).toBeCollapsed();
  });
});

describe("QuestionCard", () => {
  const question: Question = {
    tool_call_id: "q1",
    questions: [
      { question: "Which database?", topic: "Storage", options: ["Postgres", "SQLite"], multi: false },
      { question: "Which tests?", topic: "Tests", options: ["Unit", "E2E"], multi: true },
      { question: "Anything else?", topic: "Notes", options: [], multi: false },
    ],
  };
  const mount = async (onAnswer = jest.fn(), onSkip = jest.fn()) => {
    const out = await render(<QuestionCard question={question} onAnswer={onAnswer} onSkip={onSkip} />);
    return { ...out, onAnswer, onSkip };
  };
  const own = () => screen.getByLabelText("Or answer in your own words");

  it("says which question of how many", async () => {
    await mount();
    expect(screen.getByText("1 of 3")).toBeTruthy();
    expect(screen.getByText("Which database?")).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Postgres" })).toBeTruthy();
  });

  it("keeps picks and typed text across a re-render", async () => {
    const { rerender, onAnswer, onSkip } = await mount();
    await fireEvent.press(screen.getByRole("radio", { name: "SQLite" }));
    await fireEvent.press(button("Next question"));
    await fireEvent.changeText(own(), "and lint");
    // A state message with the same question comes in.
    await rerender(<QuestionCard question={{ ...question }} onAnswer={onAnswer} onSkip={onSkip} />);
    expect(own().props.value).toBe("and lint");
    await fireEvent.press(button("Back"));
    expect(screen.getByRole("radio", { name: "SQLite" })).toBeChecked();
  });

  it("skips the questionnaire on a second tap", async () => {
    const { onSkip } = await mount();
    await fireEvent.press(button("Skip"));
    expect(onSkip).not.toHaveBeenCalled();
    await fireEvent.press(button("Skip all?"));
    expect(onSkip).toHaveBeenCalledTimes(1);
  });

  it("answers every question from the last one", async () => {
    const { onAnswer } = await mount();
    await fireEvent.press(screen.getByRole("radio", { name: "Postgres" }));
    await fireEvent.press(button("Next question"));
    expect(screen.getByText("2 of 3")).toBeTruthy();
    expect(screen.getByText("Pick any that apply")).toBeTruthy();
    await fireEvent.press(screen.getByRole("checkbox", { name: "Unit" }));
    await fireEvent.press(screen.getByRole("checkbox", { name: "E2E" }));
    await fireEvent.press(button("Next question"));
    expect(button("Answer")).toBeDisabled();
    await fireEvent.changeText(own(), "no");
    expect(button("Answer")).toBeEnabled();
    await fireEvent.press(button("Answer"));
    expect(onAnswer).toHaveBeenCalledWith(["Postgres", "Unit, E2E", "no"]);
  });

  it("goes on from the keyboard's return key", async () => {
    const { onAnswer } = await mount();
    await fireEvent.changeText(own(), "MySQL");
    await fireEvent(own(), "submitEditing");
    expect(screen.getByText("2 of 3")).toBeTruthy();
    expect(onAnswer).not.toHaveBeenCalled();
  });
});

describe("SecretCard on the page", () => {
  const secret = (over: Partial<SecretRequest> = {}): SecretRequest => ({
    id: 4,
    label: "GitHub login",
    reason: "To push the branch.",
    url: "https://github.com/settings/tokens",
    fields: [
      { name: "user", label: "User name" },
      { name: "password", label: "Password" },
    ],
    private: true,
    ...over,
  });
  const mount = async (r: SecretRequest) => {
    const onSave = jest.fn();
    const onDecline = jest.fn();
    await render(<SecretCard secret={r} onSave={onSave} onDecline={onDecline} />);
    return { onSave, onDecline };
  };

  it("saves once every field is filled, masked until shown", async () => {
    const { onSave } = await mount(secret());
    const password = () => screen.getByLabelText("Password");
    expect(password().props.secureTextEntry).toBe(true);
    await fireEvent.changeText(screen.getByLabelText("User name"), "octocat");
    expect(button("Save")).toBeDisabled();
    await fireEvent.changeText(password(), "hunter2");
    await fireEvent.press(button("Show Password"));
    expect(password().props.secureTextEntry).toBe(false);
    expect(button("Hide Password")).toBeTruthy();
    await fireEvent.press(button("Save"));
    expect(onSave).toHaveBeenCalledWith(["octocat", "hunter2"]);
    expect(password().props.value).toBe("");
  });

  it("offers no keychain, which a page cannot open", async () => {
    await mount(secret());
    expect(screen.queryByText("Keep it")).toBeNull();
    expect(screen.queryByRole("radio")).toBeNull();
  });

  it("offers only Decline over a connection that is not encrypted", async () => {
    const { onDecline, onSave } = await mount(secret({ private: false }));
    expect(screen.getByRole("alert")).toHaveTextContent(NOT_PRIVATE);
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
    expect(screen.queryByLabelText("Password")).toBeNull();
    await fireEvent.press(button("Decline"));
    expect(onDecline).toHaveBeenCalled();
    expect(onSave).not.toHaveBeenCalled();
  });

  it("links only to web pages", async () => {
    await mount(secret({ url: "javascript:alert(1)" }));
    expect(screen.queryByText("javascript:alert(1)")).toBeNull();
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("links to the page that makes the secret", async () => {
    await mount(secret());
    expect(screen.getByRole("link", { name: "https://github.com/settings/tokens" })).toBeTruthy();
  });
});
