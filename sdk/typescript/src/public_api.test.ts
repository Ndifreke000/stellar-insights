import { fileURLToPath } from "node:url";
import { readdirSync } from "node:fs";
import ts from "typescript";
import { expect, it } from "vitest";

const src = fileURLToPath(new URL(".", import.meta.url));

/** Every name consumers can import from the package, types included. */
function publicExports(): string[] {
  const entry = `${src}index.ts`;
  const program = ts.createProgram([entry], {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    target: ts.ScriptTarget.ES2022,
    skipLibCheck: true,
    noEmit: true,
  });
  const checker = program.getTypeChecker();
  const module = checker.getSymbolAtLocation(program.getSourceFile(entry)!)!;
  return checker.getExportsOfModule(module).map((s) => s.name).sort();
}

// A changed snapshot means the public API changed: a removed name is a breaking change.
it("keeps the public API surface", () => {
  expect(publicExports()).toMatchSnapshot();
});

it("keeps all types in one hand-written module next to the generated one", () => {
  expect(readdirSync(`${src}types`).sort()).toEqual(["generated.ts", "index.ts"]);
});
