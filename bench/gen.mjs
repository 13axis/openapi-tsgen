// Generates synthetic fixtures for the "type cost vs number of paths" benchmark.
// Writes only into ./.out/{old,new}-{N}/ (api-types.d.ts, bench.ts, tsconfig.json).
//
// Shape is modelled on a large real-world generated file: per-resource inline item
// schemas, filter query params, and inline error bodies on every operation.
//   old = openapi-typescript output, consumed by openapi-fetch + openapi-react-query
//   new = same paths/components/operations (compat), errors hoisted to shared
//         aliases, plus a precomputed `Routes` map consumed by client-new.d.ts
//
//   BENCH_NODE_MODULES=<dir> node bench/gen.mjs
//
// BENCH_NODE_MODULES: a node_modules dir holding openapi-fetch, openapi-react-query,
// @tanstack/react-query and typescript; the fixtures resolve their imports there.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OUT = path.join(HERE, ".out");
const NODE_MODULES = process.env.BENCH_NODE_MODULES;
if (!NODE_MODULES) {
  console.error("set BENCH_NODE_MODULES to a node_modules dir (see the header of this file)");
  process.exit(2);
}
const SIZES = [50, 100, 250, 500, 750, 1000, 1500, 2000, 3000];

const NO_PARAMS = "{ query?: never; header?: never; path?: never; cookie?: never; }";
const HEADERS = "headers: { [name: string]: unknown; };";
const OTHER_METHODS = ["put", "delete", "options", "head", "patch", "trace"];

const errorBody = (status, message) => `{
                        /** @description HTTP status code */
                        status: ${status};
                        code: string;
                        /** @description Human-readable reason. Domain-specific; do not branch on it. */
                        message: string;
                        requestId?: string;
                        root?: { message: string; }[];
                        fields?: { path: string; message: string; }[];
                        meta?: { [key: string]: string; };
                    }`;

const ERRORS = { 401: "Unauthorized", 403: "Forbidden", 404: "Not Found", 409: "Conflict", 422: "Unprocessable Entity" };
const GET_ERRORS = [401, 403, 404, 422];
const BYID_ERRORS = [401, 403, 404];
const POST_ERRORS = [401, 403, 409, 422];

const item = (k) => `{
                        id: string;
                        /** @enum {string} */
                        kind: "r${k}";
                        name: string;
                        /** @enum {string} */
                        status: "draft" | "active" | "archived";
                        amount: number;
                        tags: string[];
                        owner: { id: string; name: string; } | null;
                        notes: string | null;
                        createdAt: string;
                        updatedAt: string;
                    }`;

const filterQuery = (k) =>
  ["id", "name", "status", `ref${k}`]
    .flatMap((f) => [
      `"filter[${f}][eq]"?: string;`,
      `"filter[${f}][in]"?: string[];`,
    ])
    .concat(["q?: string | null;", "cursor?: number;", "limit?: number;"])
    .join("\n                ");

const mutationInput = `{
                        name: string;
                        /** @enum {string} */
                        status: "draft" | "active" | "archived";
                        amount: number;
                        tags: string[];
                        ownerId: string | null;
                        notes: string | null;
                    }`;

function response(status, body) {
  return `            ${status}: {
                ${HEADERS}
                content: {
                    "application/json": ${body};
                };
            };`;
}

function errorRef(dedupe, status) {
  return dedupe ? `_E${status}` : errorBody(status, ERRORS[status]);
}

function operations(k, dedupe) {
  const cap = `R${k}`;
  const errs = (list) => list.map((s) => response(s, errorRef(dedupe, s))).join("\n");
  return `    get${cap}: {
        parameters: {
            query?: {
                ${filterQuery(k)}
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
${response(200, `{ items: ${item(k)}[]; pagination: { page: number; limit: number; size: number; total: number; }; }`)}
${errs(GET_ERRORS)}
        };
    };
    post${cap}: {
        parameters: ${NO_PARAMS};
        requestBody: {
            content: {
                "application/json": ${mutationInput};
            };
        };
        responses: {
${response(200, "{ id: string; }")}
${errs(POST_ERRORS)}
        };
    };
    get${cap}ById: {
        parameters: {
            query?: never;
            header?: never;
            path: { id: string; };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
${response(200, item(k))}
${errs(BYID_ERRORS)}
        };
    };
`;
}

function pathItem(p, methods) {
  const lines = [`    "${p}": {`, `        parameters: ${NO_PARAMS}`];
  for (const m of ["get", "post", ...OTHER_METHODS]) {
    lines.push(methods[m] ? `        ${m}: operations["${methods[m]}"];` : `        ${m}?: never;`);
  }
  lines.push("    };");
  return lines.join("\n");
}

function routes(resources) {
  const union = (list) => list.map((s) => `_E${s}`).join(" | ");
  const get = [];
  const post = [];
  for (let k = 0; k < resources; k++) {
    get.push(`        "/r${k}": {
            init: { params?: { query?: operations["getR${k}"]["parameters"]["query"]; }; };
            initRequired: false;
            data: operations["getR${k}"]["responses"][200]["content"]["application/json"];
            error: ${union(GET_ERRORS)};
        };`);
    get.push(`        "/r${k}/{id}": {
            init: { params: { path: { id: string; }; }; };
            initRequired: true;
            data: operations["getR${k}ById"]["responses"][200]["content"]["application/json"];
            error: ${union(BYID_ERRORS)};
        };`);
    post.push(`        "/r${k}": {
            init: { body: operations["postR${k}"]["requestBody"]["content"]["application/json"]; };
            initRequired: true;
            data: operations["postR${k}"]["responses"][200]["content"]["application/json"];
            error: ${union(POST_ERRORS)};
        };`);
  }
  return `export interface Routes {
    get: {
${get.join("\n")}
    };
    post: {
${post.join("\n")}
    };
}
`;
}

function typesFile(n, variant) {
  const dedupe = variant === "new";
  const resources = n / 2; // each resource = "/rK" (get+post) and "/rK/{id}" (get)
  const paths = [];
  const ops = [];
  for (let k = 0; k < resources; k++) {
    paths.push(pathItem(`/r${k}`, { get: `getR${k}`, post: `postR${k}` }));
    paths.push(pathItem(`/r${k}/{id}`, { get: `getR${k}ById` }));
    ops.push(operations(k, dedupe));
  }
  const shared = dedupe
    ? Object.keys(ERRORS)
        .map((s) => `type _E${s} = ${errorBody(s, ERRORS[s])};`)
        .join("\n") + "\n"
    : "";
  return `${shared}export interface paths {
${paths.join("\n")}
}
export type webhooks = Record<string, never>;
export interface components {
    schemas: never;
    responses: never;
    parameters: never;
    requestBodies: never;
    headers: never;
    pathItems: never;
}
export type $defs = Record<string, never>;
export interface operations {
${ops.join("")}}
${dedupe ? routes(resources) : ""}`;
}

// Identical call sites for both variants: the API must not change.
function calls() {
  const lines = [];
  for (let k = 0; k < 20; k++) {
    lines.push(
      k % 4 === 0
        ? `  $api.useQuery("get", "/r${k}", { params: { query: { limit: 10 } } }, { enabled: true, select: (d) => d.items }),`
        : `  $api.useQuery("get", "/r${k}", { params: { query: { limit: 10, "filter[status][in]": ["active"] } } }),`,
    );
    lines.push(`  $api.useQuery("get", "/r${k}/{id}", { params: { path: { id: "x" } } }),`);
  }
  const muts = [];
  for (let k = 0; k < 20; k++) {
    muts.push(
      `  $api.useMutation("post", "/r${k}", { onSuccess: (d) => d.id, onError: (e) => e.code }),`,
    );
  }
  return `export const queries = [\n${lines.join("\n")}\n];\n\nexport const mutations = [\n${muts.join("\n")}\n];\n`;
}

function benchFile(variant) {
  const header =
    variant === "old"
      ? `import createFetchClient from "openapi-fetch";
import createClient from "openapi-react-query";
import type { paths } from "./api-types";

const $api = createClient(createFetchClient<paths>({ baseUrl: "/" }));
`
      : `import { createQueryClient } from "../../client-new";
import type { Routes } from "./api-types";

const $api = createQueryClient<Routes>();
`;
  return `${header}\n${calls()}`;
}

const tsconfig = JSON.stringify(
  {
    compilerOptions: {
      strict: true,
      target: "ES2022",
      lib: ["ES2022", "DOM"],
      module: "preserve",
      moduleResolution: "bundler",
      noEmit: true,
      skipLibCheck: true,
      types: [],
      paths: { "*": [`${path.resolve(NODE_MODULES)}/*`] },
    },
    files: ["bench.ts"],
  },
  null,
  2,
);

fs.rmSync(OUT, { recursive: true, force: true });
for (const n of SIZES) {
  for (const variant of ["old", "new"]) {
    const dir = path.join(OUT, `${variant}-${n}`);
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, "api-types.d.ts"), typesFile(n, variant));
    fs.writeFileSync(path.join(dir, "bench.ts"), benchFile(variant));
    fs.writeFileSync(path.join(dir, "tsconfig.json"), tsconfig);
  }
}
console.log(`wrote ${SIZES.length * 2} fixtures to ${OUT}`);
