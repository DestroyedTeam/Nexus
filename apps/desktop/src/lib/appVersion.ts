import desktopPkg from "../../package.json";

export const APP_VERSION: string =
  typeof desktopPkg?.version === "string" && desktopPkg.version.trim().length > 0
    ? desktopPkg.version.trim()
    : "0.2.7";
