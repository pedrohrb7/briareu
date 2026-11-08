import { ESLint } from "eslint";
import { describe, expect, it } from "vitest";

// The rule lives in eslint.config.js: only src/lib/bridge.ts may import @tauri-apps/*.
const source = 'import { invoke } from "@tauri-apps/api/core";\nexport const call = invoke;\n';

async function restrictedImportMessages(filePath: string, text = source) {
  const eslint = new ESLint({ cwd: process.cwd() });
  const [result] = await eslint.lintText(text, { filePath });
  return (result?.messages ?? []).filter((message) => message.ruleId === "no-restricted-imports");
}

describe("@tauri-apps import restriction", () => {
  it("fails lint outside bridge.ts", async () => {
    const messages = await restrictedImportMessages("src/lib/appStore.ts");
    expect(messages).toHaveLength(1);
    expect(messages[0]?.message).toContain("Only src/lib/bridge.ts");
  }, 60_000);

  it("also catches other @tauri-apps packages in components", async () => {
    const text = 'import { open } from "@tauri-apps/plugin-dialog";\nexport const x = open;\n';
    expect(await restrictedImportMessages("src/App.tsx", text)).toHaveLength(1);
  }, 60_000);

  it("allows bridge.ts", async () => {
    expect(await restrictedImportMessages("src/lib/bridge.ts")).toHaveLength(0);
  }, 60_000);
});
