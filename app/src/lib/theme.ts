export type Theme = "dark" | "light";

/** The backend stores a free-form string; unknown values fall back to Aurora. */
export function normalizeTheme(value: string | null | undefined): Theme {
  return value === "light" ? "light" : "dark";
}

export function applyTheme(value: string | null | undefined) {
  const theme = normalizeTheme(value);
  document.documentElement.dataset.theme = theme;
  try {
    localStorage.setItem("manka.theme", theme);
  } catch {
    /* storage may be disabled; the current window still switches */
  }
  return theme;
}

export function storedTheme(): Theme {
  try {
    return normalizeTheme(localStorage.getItem("manka.theme"));
  } catch {
    return "dark";
  }
}
