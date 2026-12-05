export type Handler = (params: Record<string, string>) => string;
type Route = { pattern: string; handler: Handler };

export class Router {
  private routes: Route[] = [];
  add(pattern: string, handler: Handler): void {
    this.routes.push({ pattern, handler });
  }
  dispatch(path: string): string {
    const pathParts = path.split("/").filter(Boolean);
    for (const route of this.routes) {
      const patternParts = route.pattern.split("/").filter(Boolean);
      if (patternParts.length !== pathParts.length) continue;
      const params: Record<string, string> = {};
      let matches = true;
      for (let index = 0; index < patternParts.length; index++) {
        const patternPart = patternParts[index];
        const pathPart = pathParts[index];
        if (patternPart.startsWith(":")) params[patternPart.slice(1)] = pathPart;
        else if (patternPart !== pathPart) { matches = false; break; }
      }
      if (matches) return route.handler(params);
    }
    return undefined;
  }
}
