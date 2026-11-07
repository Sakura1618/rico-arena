// Throwaway: injects deterministic gas metering into bot source.
// Every loop body and function body pays a static weight, so the cost of a decision
// depends only on the code path taken, never on the machine or the JIT.
//
// Loops charge a function-local counter that the JIT keeps in a register, and only
// settle with the shared meter every FLUSH units, at loop exit and before a return.
import { parse } from 'acorn';
import { fullAncestor } from 'acorn-walk';

const FLUSH = 4096;
const LOOPS = new Set(['ForStatement', 'WhileStatement', 'DoWhileStatement', 'ForInStatement', 'ForOfStatement']);
const FUNCTIONS = new Set(['FunctionDeclaration', 'FunctionExpression', 'ArrowFunctionExpression']);

// Counts nodes in a body without descending into nested loops or functions, which pay for themselves.
function weigh(node) {
  let weight = 1;
  const visit = value => {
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

const entryMeter = weight => `if((__gas-=${weight})<0)__out();`;
const loopMeter = weight => `__l+=${weight};if(__l>${FLUSH}){__gas-=__l;__l=0;if(__gas<0)__out();}`;
const settle = '__gas-=__l;__l=0;';

export function instrument(source) {
  const ast = parse(source, { ecmaVersion: 'latest', sourceType: 'script', allowReturnOutsideFunction: true });
  const edits = [];
  let order = 0;
  const insert = (at, text, rank = 0) => edits.push({ at, text, rank, order: order++ });
  const owner = ancestors => {
    for (let i = ancestors.length - 2; i >= 0; i--) if (FUNCTIONS.has(ancestors[i].type)) return ancestors[i];
    return null;
  };

  const hasLoop = new Set();
  fullAncestor(ast, (node, _state, ancestors) => {
    if (LOOPS.has(node.type)) { const fn = owner(ancestors); if (fn) hasLoop.add(fn); }
  });

  const bodyStart = block => {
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
      // A label must stay on the loop, so the settling block wraps the label as well.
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
      // Without this, a bot could catch the budget error and keep running forever.
      insert(node.body.start + 1, 'if(__gas<0)__out();');
    } else if (node.type === 'ReturnStatement') {
      const fn = owner(ancestors);
      if (fn && hasLoop.has(fn)) { insert(node.start, `{${settle}`, 1); insert(node.end, '}', -1); }
    }
  });

  // Applied from the end of the file. At one position, closers run before openers in source order.
  edits.sort((a, b) => b.at - a.at || a.rank - b.rank || b.order - a.order);
  let out = source;
  for (const { at, text } of edits) out = out.slice(0, at) + text + out.slice(at);
  return out;
}
