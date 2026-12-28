// 只实现组件测试需要的节点、属性与事件。Svelte 的 tree 模板直接调用创建节点的接口。
class TestNode extends EventTarget {
  parentNode: TestNode | null = null;
  childNodes: TestNode[] = [];

  constructor(readonly nodeType: number, readonly nodeName: string, public nodeValue: string | null = null) {
    super();
  }

  get firstChild(): TestNode | null { return this.childNodes[0] ?? null; }
  get lastChild(): TestNode | null { return this.childNodes.at(-1) ?? null; }
  get nextSibling(): TestNode | null {
    const siblings = this.parentNode?.childNodes;
    return siblings?.[siblings.indexOf(this) + 1] ?? null;
  }
  get textContent(): string {
    return this.nodeType === 3 ? this.nodeValue ?? "" : this.childNodes.map((node) => node.textContent).join("");
  }
  set textContent(text: string) {
    for (const child of [...this.childNodes]) child.remove();
    if (text) this.appendChild(new TestText(text));
  }

  appendChild(node: TestNode) {
    return this.insertBefore(node, null);
  }

  insertBefore(node: TestNode, anchor: TestNode | null) {
    if (node.nodeType === 11) {
      for (const child of [...node.childNodes]) this.insertBefore(child, anchor);
    } else {
      node.remove();
      const index = anchor === null ? this.childNodes.length : this.childNodes.indexOf(anchor);
      this.childNodes.splice(index, 0, node);
      node.parentNode = this;
    }
    return node;
  }

  before(node: TestNode) { this.parentNode?.insertBefore(node, this); }
  after(node: TestNode) { this.parentNode?.insertBefore(node, this.nextSibling); }
  remove() {
    if (this.parentNode) this.parentNode.removeChild(this);
  }
  removeChild(node: TestNode) {
    this.childNodes.splice(this.childNodes.indexOf(node), 1);
    node.parentNode = null;
    return node;
  }

  cloneNode(deep: boolean): TestNode {
    const clone = this instanceof TestElement ? createElement(this.nodeName)
      : this instanceof TestText ? new TestText(this.nodeValue ?? "")
      : this instanceof TestComment ? new TestComment(this.nodeValue ?? "")
      : new TestNode(this.nodeType, this.nodeName, this.nodeValue);
    if (this instanceof TestElement && clone instanceof TestElement) {
      for (const [key, value] of this.attrs) clone.setAttribute(key, value);
    }
    if (deep) for (const child of this.childNodes) clone.appendChild(child.cloneNode(true));
    return clone;
  }

  compareDocumentPosition(other: TestNode) {
    let root: TestNode = this;
    while (root.parentNode) root = root.parentNode;
    const nodes = [...root.walk()];
    return nodes.indexOf(this) < nodes.indexOf(other) ? 4 : 2;
  }

  *walk(): Iterable<TestNode> {
    yield this;
    for (const child of this.childNodes) yield* child.walk();
  }

  override dispatchEvent(event: Event) {
    const path: TestNode[] = [this];
    for (let ancestor = this.parentNode; ancestor; ancestor = ancestor.parentNode) path.push(ancestor);
    Object.defineProperties(event, {
      target: { value: this },
      composedPath: { value: () => path },
    });
    for (const node of path) {
      EventTarget.prototype.dispatchEvent.call(node, event);
      if (!event.bubbles || event.cancelBubble) break;
    }
    return !event.defaultPrevented;
  }
}

class TestText extends TestNode {
  constructor(data: string) { super(3, "#text", data); }
}

class TestComment extends TestNode {
  constructor(data: string) { super(8, "#comment", data); }
}

class TestElement extends TestNode {
  attrs = new Map<string, string>();
  checked = false;
  disabled = false;
  /** 只认整条写入与逐项改写；同一项改几次时以最后一次为准。 */
  readonly style = {
    cssText: "",
    setProperty(name: string, value: string) {
      this.removeProperty(name);
      this.cssText += `${name}: ${value};`;
    },
    removeProperty(name: string) {
      this.cssText = this.cssText.split(";").filter((rule) => rule.trim() !== "" && rule.split(":")[0]?.trim() !== name).map((rule) => `${rule};`).join("");
    },
  };
  private inputValue = "";

  constructor(name: string) { super(1, name.toUpperCase()); }

  get className() { return this.getAttribute("class") ?? ""; }
  set className(value: string) { this.setAttribute("class", value); }
  readonly classList = {
    toggle: (name: string, force: boolean) => {
      const classes = new Set(this.className.split(/\s+/).filter(Boolean));
      if (force) classes.add(name);
      else classes.delete(name);
      this.className = [...classes].join(" ");
      return force;
    },
  };
  get value() { return this.inputValue; }
  set value(value: string) { this.inputValue = value; }
  get tagName() { return this.nodeName; }
  getAttribute(key: string) { return this.attrs.get(key) ?? null; }
  setAttribute(key: string, value: string) { this.attrs.set(key, String(value)); }
  hasAttribute(key: string) { return this.attrs.has(key); }
  removeAttribute(key: string) { this.attrs.delete(key); }
  focus() {}
  click() {
    if (!this.disabled) this.dispatchEvent(new Event("click", { bubbles: true }));
  }
}

class TestOption extends TestElement {
  private chosen = false;

  constructor() { super("option"); }

  get selected() { return this.chosen; }
  set selected(selected: boolean) {
    if (selected && this.parentNode instanceof TestSelect) {
      for (const option of this.parentNode.options) option.chosen = false;
    }
    this.chosen = selected;
  }
}

class TestSelect extends TestElement {
  constructor() { super("select"); }

  get options() {
    return [...this.walk()].filter((node): node is TestOption => node instanceof TestOption);
  }
  get selectedIndex() { return this.options.findIndex((option) => option.selected); }
  set selectedIndex(index: number) {
    this.options.forEach((option, optionIndex) => { option.selected = index === optionIndex; });
  }
  override get value() { return this.options[this.selectedIndex]?.value ?? ""; }
  override set value(value: string) {
    this.selectedIndex = this.options.findIndex((option) => option.value === value);
  }
  querySelector(selector: string): TestOption | null {
    switch (selector) {
      case ":checked": return this.options[this.selectedIndex] ?? null;
      case "[selected]": return this.options.find((option) => option.hasAttribute("selected")) ?? null;
      case "option:not([disabled])": return this.options.find((option) => !option.disabled) ?? null;
      default: throw new Error(`测试 DOM 不支持该选项选择器：${selector}`);
    }
  }
}

function createElement(name: string): TestElement {
  switch (name.toLowerCase()) {
    case "option": return new TestOption();
    case "select": return new TestSelect();
    default: return new TestElement(name);
  }
}

// 测试中的选项在挂载时生成。Svelte 在绑定选择框时会注册观察器。
class TestMutationObserver {
  observe() {}
  disconnect() {}
}

class TestMediaElement extends TestElement {}

class TestDocument extends TestNode {
  body = new TestElement("body");

  constructor() {
    super(9, "#document");
    this.appendChild(this.body);
  }

  createElement(name: string) { return createElement(name); }
  createElementNS(_namespace: string, name: string) { return this.createElement(name); }
  createTextNode(data: string) { return new TestText(data); }
  createComment(data: string) { return new TestComment(data); }
  createDocumentFragment() { return new TestNode(11, "#document-fragment"); }
  importNode(node: TestNode, deep: boolean) { return node.cloneNode(deep); }
}

export default {
  name: "svelte-dom",
  viteEnvironment: "client",
  setup(global: typeof globalThis) {
    const document = new TestDocument();
    const window = Object.assign(new EventTarget(), { document, innerWidth: 1200 });
    const globals = { document, window, Node: TestNode, Element: TestElement, Text: TestText,
      Comment: TestComment, HTMLMediaElement: TestMediaElement, MutationObserver: TestMutationObserver };
    Object.assign(global, globals);
    return {
      teardown() {
        for (const key of Object.keys(globals)) Reflect.deleteProperty(global, key);
      },
    };
  },
};
