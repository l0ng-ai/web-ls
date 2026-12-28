// Starts web-ls and connects it to the editor; everything else is the server's.

const vscode = require("vscode");
const { LanguageClient, TransportKind } = require("vscode-languageclient/node");

const LANGUAGES = [
  "typescript",
  "typescriptreact",
  "javascript",
  "javascriptreact",
  "vue",
  "svelte",
  "astro",
  "html",
  "css",
  "scss",
  "less",
];

/** @type {LanguageClient | undefined} */
let client;

function createClient() {
  const config = vscode.workspace.getConfiguration("web-ls");
  const server = {
    command: config.get("path", "web-ls"),
    args: ["--stdio"],
    transport: TransportKind.stdio,
  };
  return new LanguageClient(
    "web-ls",
    "web-ls",
    { run: server, debug: server },
    {
      documentSelector: LANGUAGES.map((language) => ({ scheme: "file", language })),
      initializationOptions: {
        // The project's own code runs only in a workspace the user trusts.
        runExternalCode: vscode.workspace.isTrusted && config.get("runExternalCode", false),
      },
    },
  );
}

async function start() {
  client = createClient();
  try {
    await client.start();
  } catch (error) {
    vscode.window.showErrorMessage(`web-ls did not start: ${error.message}`);
  }
}

async function stop() {
  const running = client;
  client = undefined;
  // A client that failed to start cannot be stopped.
  if (running?.isRunning()) {
    await running.stop();
  }
}

exports.activate = async (context) => {
  context.subscriptions.push(
    vscode.commands.registerCommand("web-ls.restart", async () => {
      await stop();
      await start();
    }),
    vscode.workspace.onDidChangeConfiguration(async (event) => {
      if (event.affectsConfiguration("web-ls")) {
        await stop();
        await start();
      }
    }),
  );
  await start();
};

exports.deactivate = stop;
