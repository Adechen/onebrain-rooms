const LEGACY_MIGRATION_PROJECT_ID =
  "11111111-1111-4111-8111-111111111111";
const LEGACY_MIGRATION_PROJECT_MARKER = "__migrate__:legacy_chat_sessions";
const LEGACY_MIGRATION_PROJECT_LABEL = "旧版本会话";
const LEGACY_MIGRATION_PROJECT_LABEL_KEY = "sidebar.project.legacyName";
/** Names the migration has given the project; anything else is the user's. */
const LEGACY_MIGRATION_DEFAULT_NAMES = new Set(["旧版本会话", "已迁移会话", ""]);

type ProjectDisplaySource = {
  id: string;
  name: string;
  description?: string | null;
};

/** Returns the key itself when there is no translation, like the app's `t`. */
type Translate = (key: string) => string;

export const isLegacyMigrationProject = (
  project: ProjectDisplaySource,
): boolean =>
  project.id === LEGACY_MIGRATION_PROJECT_ID ||
  project.description === LEGACY_MIGRATION_PROJECT_MARKER;

/**
 * The project's name. The project made for chats from before projects is
 * named in the user's language until the user renames it.
 */
export const projectDisplayName = (
  project: ProjectDisplaySource,
  t?: Translate,
): string => {
  if (
    !isLegacyMigrationProject(project) ||
    !LEGACY_MIGRATION_DEFAULT_NAMES.has(project.name.trim())
  ) {
    return project.name;
  }
  const translated = t?.(LEGACY_MIGRATION_PROJECT_LABEL_KEY);
  return translated && translated !== LEGACY_MIGRATION_PROJECT_LABEL_KEY
    ? translated
    : LEGACY_MIGRATION_PROJECT_LABEL;
};

export const projectDisplayDescription = (
  project: ProjectDisplaySource,
): string =>
  project.description === LEGACY_MIGRATION_PROJECT_MARKER
    ? ""
    : project.description ?? "";

/**
 * The name to store when the edit form is saved. A name the user left as
 * shown keeps its stored value, so a translated default stays a default.
 */
export const projectNameToSave = (
  storedName: string,
  shownName: string,
  typedName: string,
): string => (typedName.trim() === shownName.trim() ? storedName : typedName);
