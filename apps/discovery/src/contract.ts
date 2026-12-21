export type HierarchyNode = {
  name: string;
  path: string;
  kind: "dir" | "module" | "class" | "function" | "method";
  lines: number;
  children: HierarchyNode[];
  role?: "test" | "migration";
  id?: string;
  dependsOn?: string[];
  tests?: string[];
  hazards?: string[];
  startLine?: number;
  endLine?: number;
};

export type Route = {
  framework: string;
  kind: "url" | "endpoint" | "include" | "page-type";
  pattern: string | null;
  methods: string[] | null;
  name: string | null;
  handler: string | null;
  handlerId: string | null;
  file: string;
  line: number;
  template?: string | null;
  fields?: string[];
};

export type Util = {
  id: string;
  file: string;
  why: "module-name" | "pure-function";
  usedBy: number;
};

export type DiscoveryDocument = {
  schemaVersion: "0.1";
  generatedAt: string;
  source: { repoUrl: string | null; commit: string | null };
  summary: {
    language: "python" | "javascript" | "typescript";
    files: number;
    lines: number;
    routes: number;
    utils: number;
    frameworks: string[];
  };
  hierarchy: HierarchyNode;
  routes: Route[];
  utils: Util[];
  skippedFiles: { file: string; reason: string }[];
  profile: unknown;
  profileError?: string;
  routeProfile?: unknown;
  routeProfileError?: string;
};
