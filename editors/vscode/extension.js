// Starts web-ls and connects it to the editor; everything else is the server's.

const fs = require("node:fs");
const path = require("node:path");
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

// What the user types to get text inserted, such as a closing tag.
const AUTO_INSERT = new Set([">", "/", "="]);

/** @type {LanguageClient | undefined} */
let client;

/** The binary the user names, the one packaged with the extension, or the one in PATH. */
function serverPath() {
  const configured = vscode.workspace.getConfiguration("web-ls").get("path", "");
  const name = process.platform === "win32" ? "web-ls.exe" : "web-ls";
  const packaged = path.join(__dirname, "server", name);
  return configured || (fs.existsSync(packaged) ? packaged : name);
}

function createClient() {
  const config = vscode.workspace.getConfiguration("web-ls");
  const server = {
    command: serverPath(),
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
      middleware: {
        async provideCompletionItem(document, position, context, token, next) {
          const result = await next(document, position, context, token);
          for (const item of Array.isArray(result) ? result : (result?.items ?? [])) {
            const text = item.insertText?.value ?? "";
            // The value comes next: suggest it. An item can have a command of its own, such as an import.
            if (!item.command && /^[-\w]+: \$0;$|^[-:\w]+="\$0"$/.test(text)) {
              item.command = { command: "editor.action.triggerSuggest", title: "Suggest" };
            }
          }
          return result;
        },
      },
    },
  );
}

/** Asks the server what to insert after the character that was just typed. */
async function autoInsert({ document, contentChanges, reason }) {
  const change = contentChanges[0];
  const editor = vscode.window.activeTextEditor;
  if (
    reason !== undefined ||
    contentChanges.length !== 1 ||
    change.rangeLength !== 0 ||
    !AUTO_INSERT.has(change.text) ||
    editor?.document !== document ||
    editor.selections.length !== 1 ||
    !LANGUAGES.includes(document.languageId) ||
    !client?.isRunning() ||
    !vscode.workspace.getConfiguration("web-ls", document).get("autoInsert", true)
  ) {
    return;
  }
  const { version } = document;
  // The client tells the server about the change in a listener of its own, which can run after this one.
  await new Promise(setImmediate);
  const position = change.range.start.translate(0, 1);
  let result;
  try {
    result = await client.sendRequest("textDocument/_vs_onAutoInsert", {
      _vs_textDocument: { uri: document.uri.toString() },
      _vs_position: { line: position.line, character: position.character },
      _vs_ch: change.text,
      _vs_options: { tabSize: 2, insertSpaces: true },
    });
  } catch {
    // A server that is restarting has no answer, and typing goes on without one.
    return;
  }
  // The user typed on: the answer is about a text that is gone.
  if (result && document.version === version && vscode.window.activeTextEditor === editor) {
    const { range, newText } = result._vs_textEdit;
    await editor.insertSnippet(
      new vscode.SnippetString(newText),
      new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character),
      { undoStopBefore: false, undoStopAfter: false },
    );
  }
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
    vscode.workspace.onDidChangeTextDocument(autoInsert),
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
