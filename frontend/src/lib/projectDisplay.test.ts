// Smoke tests for migration project display helpers.
//
// Run with:
//     pnpm exec tsx src/lib/projectDisplay.test.ts

import {
  isLegacyMigrationProject,
  projectDisplayDescription,
  projectDisplayName,
  projectNameToSave,
} from "./projectDisplay";

let failures = 0;
const check = (label: string, cond: boolean, detail?: unknown) => {
  if (cond) {
    // eslint-disable-next-line no-console
    console.log(`  ok  ${label}`);
  } else {
    failures += 1;
    // eslint-disable-next-line no-console
    console.error(`  FAIL ${label}`, detail ?? "");
  }
};

console.log("projectDisplay");

const migratedProject = {
  id: "11111111-1111-4111-8111-111111111111",
  name: "已迁移会话",
  description: "__migrate__:legacy_chat_sessions",
};
const regularProject = {
  id: "project-1",
  name: "API Project",
  description: "Loaded from project API",
};

check(
  "labels migrated projects as legacy sessions",
  projectDisplayName(migratedProject) === "旧版本会话",
);
check(
  "hides migration marker descriptions",
  projectDisplayDescription(migratedProject) === "",
);
check(
  "detects migrated projects",
  isLegacyMigrationProject(migratedProject),
);
check(
  "keeps regular project display text unchanged",
  projectDisplayName(regularProject) === "API Project" &&
    projectDisplayDescription(regularProject) === "Loaded from project API",
);

const zhTW = (key: string) =>
  key === "sidebar.project.legacyName" ? "舊版本會話" : key;
check(
  "names migrated projects in the user's language",
  projectDisplayName(migratedProject, zhTW) === "舊版本會話" &&
    projectDisplayName({ ...migratedProject, name: "旧版本会话" }, zhTW) === "舊版本會話",
);
check(
  "falls back when the language has no name",
  projectDisplayName(migratedProject, (key) => key) === "旧版本会话",
);
check(
  "keeps the name the user gave the migrated project",
  projectDisplayName({ ...migratedProject, name: "主工作區" }, zhTW) === "主工作區",
);
check(
  "a migrated project found by id keeps its own description",
  projectDisplayDescription({ ...migratedProject, description: "mine" }) === "mine",
);

const en = (key: string) =>
  key === "sidebar.project.legacyName" ? "Earlier chats" : key;
const shown = projectDisplayName(migratedProject, zhTW);
const savedUnchanged = {
  ...migratedProject,
  name: projectNameToSave(migratedProject.name, shown, shown),
};
check(
  "saving with the name unchanged keeps it following the language",
  savedUnchanged.name === migratedProject.name &&
    projectDisplayName(savedUnchanged, en) === "Earlier chats",
);
check(
  "a typed name is saved",
  projectNameToSave(migratedProject.name, shown, "主工作區") === "主工作區",
);

if (failures > 0) {
  // eslint-disable-next-line no-console
  console.error(`\n${failures} projectDisplay assertion(s) failed.`);
  process.exit(1);
} else {
  // eslint-disable-next-line no-console
  console.log("\nAll projectDisplay assertions passed.");
}
