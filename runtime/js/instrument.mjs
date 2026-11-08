// Deterministic gas metering for bot source (idea from Battlecode's bytecode counting; the
// overhead was measured in M0 at 9-14%).
//
// Every function body and every loop body pays a static weight: the number of syntax nodes
// in it, nested functions and loops excluded (they pay for themselves). The cost of a
// decision therefore depends only on the code path taken, never on the machine or the JIT.
// Loops charge a function-local counter and settle with the shared meter every FLUSH units,
// at loop exit and before a return, so the meter is not touched on every iteration.
//
// The meter lives in a closure the bot cannot name: identifiers starting with `__` are
// rejected. Catch and finally blocks re-check the meter on entry, so catching the
// out-of-gas signal does not let a bot keep running. Work done inside built-in functions
// (sorting a huge array, say) is not metered; the runtime's wall-clock limit is the
// backstop for that.
import { parse } from 'acorn';
import { fullAncestor } from 'acorn-walk';

export const FLUSH = 4096;
const LOOPS = new Set(['ForStatement', 'WhileStatement', 'DoWhileStatement', 'ForInStatement', 'ForOfStatement']);
const FUNCTIONS = new Set(['FunctionDeclaration', 'FunctionExpression', 'ArrowFunctionExpression']);

/** Syntax nodes in a body, not descending into nested loops or functions. */
function weigh(node) {
  let weight = 1;
  const visit = (value) => {
    if (!value || typeof value !== 'object') return;
    if (Array.isArray(value)) { value.forEach(visit); return; }
    if (typeof value.type !== 'string') return;
    if (LOOPS.has(value.type) || FUNCTIONS.has(value.type)) return;
    weight++;
    for (const key of Object.keys(value)) if (key !== 'type' && key !== 'start' && key !== 'end') visit(value[key]);
  };
  if (node.type === 'BlockStatement') visit(node.body); else visit(node);
  return weight;
}

const CHECK = 'if(__gas<0)__out();';
const entryMeter = (w) => `if((__gas-=${w})<0)__out();`;
const loopMeter = (w) => `__l+=${w};if(__l>${FLUSH}){__gas-=__l;__l=0;if(__gas<0)__out();}`;
const settle = '__gas-=__l;__l=0;';

export class InstrumentError extends Error {}

/** Returns the metered source. Throws InstrumentError for syntax errors or reserved names. */
export function instrument(source) {
  let ast;
  try {
    ast = parse(source, { ecmaVersion: 'latest', sourceType: 'script' });
  } catch (e) {
    throw new InstrumentError(`syntax error: ${e.message}`);
  }
  const edits = [];
  let order = 0;
  const insert = (at, text, rank = 0) => edits.push({ at, text, rank, order: order++ });
  const owner = (ancestors) => {
    for (let i = ancestors.length - 2; i >= 0; i--) if (FUNCTIONS.has(ancestors[i].type)) return ancestors[i];
    return null;
  };

  const hasLoop = new Set();
  fullAncestor(ast, (node, _state, ancestors) => {
    if ((node.type === 'Identifier' || node.type === 'PrivateIdentifier') && node.name.startsWith('__')) {
      throw new InstrumentError(`identifier ${node.name} is reserved (names starting with __ belong to the runtime)`);
    }
    if (node.type === 'AwaitExpression' || (FUNCTIONS.has(node.type) && node.async)) {
      throw new InstrumentError('async functions are not supported: a decision is one synchronous call');
    }
    if (node.type === 'ImportExpression') {
      throw new InstrumentError('import() is not supported: a bot is one script with no modules');
    }
    if (LOOPS.has(node.type)) {
      const fn = owner(ancestors);
      if (fn) hasLoop.add(fn);
    }
  });

  const bodyStart = (block) => {
    let at = block.start + 1;
    for (const statement of block.body) {
      if (statement.directive === undefined) break;
      at = statement.end;
    }
    return at;
  };

  fullAncestor(ast, (node, _state, ancestors) => {
    if (LOOPS.has(node.type)) {
      const weight = weigh(node.body);
      if (node.body.type === 'BlockStatement') insert(node.body.start + 1, loopMeter(weight));
      else { insert(node.body.start, `{${loopMeter(weight)}`, 1); insert(node.body.end, '}', -1); }
      // A label must stay on its loop, so the settling block wraps the label too.
      let outer = node;
      for (let i = ancestors.length - 2; i >= 0 && ancestors[i].type === 'LabeledStatement'; i--) outer = ancestors[i];
      insert(outer.start, '{', 2);
      insert(outer.end, `${settle}}`, -2);
    } else if (FUNCTIONS.has(node.type)) {
      if (node.body.type === 'BlockStatement') {
        insert(bodyStart(node.body), `${hasLoop.has(node) ? 'let __l=0;' : ''}${entryMeter(weigh(node.body))}`);
      } else {
        const arrow = source.lastIndexOf('=>', node.body.start);
        insert(arrow + 2, `{${entryMeter(weigh(node.body))}return (`);
        insert(node.end, ');}', -1);
      }
    } else if (node.type === 'CatchClause') {
      insert(node.body.start + 1, CHECK);
    } else if (node.type === 'TryStatement' && node.finalizer) {
      insert(node.finalizer.start + 1, CHECK);
    } else if (node.type === 'ReturnStatement') {
      const fn = owner(ancestors);
      if (fn && hasLoop.has(fn)) { insert(node.start, `{${settle}`, 1); insert(node.end, '}', -1); }
    }
  });

  // Applied from the end of the file; at one position, closers go before openers.
  edits.sort((a, b) => b.at - a.at || a.rank - b.rank || b.order - a.order);
  let out = source;
  for (const { at, text } of edits) out = out.slice(0, at) + text + out.slice(at);
  // Top-level code pays once, like a function body, and has its own loop counter.
  return `let __l=0;${entryMeter(weigh(ast))}\n${out}`;
}
