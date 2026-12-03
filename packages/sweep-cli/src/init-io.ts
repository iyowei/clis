/**
 * 交互式终端 IO 适配 (复用 `@iyowei/cli-tty` `createReadlineSession`): 上游供 `init.ts` 与 `migrate-cli.ts` 共用,
 * 将终端交互与纯向导逻辑物理隔离以便单测注入桩 IO。
 */
import { createReadlineSession, parseConfirmAnswer } from '@iyowei/cli-tty';

import { paint } from './render.ts';

/** 交互 IO: ask 返回 null 表示取消 (Ctrl+C / EOF) */
export interface InitIO {
  /** 提问并等待一行答案; 返回 null 即取消 (hint 非空时以压暗的 [hint] 附在问句后) */
  ask(question: string, hint?: string): Promise<string | null>;
  /** 是 / 否确认; 空答取 defaultYes */
  confirm(question: string, defaultYes: boolean): Promise<boolean>;
  /** 输出一行普通信息 */
  print(line: string): void;
  /** 可选: 结束会话时释放底层资源 (如关闭 readline interface 并解挂 SIGINT 监听) */
  close?(): void;
  /** 着色开关 (非 TTY / NO_COLOR 为 false): 与清单同一降级契约 */
  color: boolean;
}

/** 创建基于 `@iyowei/cli-tty` 的受控终端交互适配 (支持管道多行投喂与 Ctrl+C / EOF 平滑退出) */
export function createReadlineIO(color: boolean): InitIO {
  const session = createReadlineSession({
    input: process.stdin,
    output: process.stdout,
  });

  return {
    color,
    ask(question, hint) {
      const glyph = paint('?', '36', color);
      const q = paint(question, '1', color);
      const hintSuffix =
        hint === undefined ? '' : ` ${paint(`[${hint}]`, '2', color)}`;
      const colon = paint(':', '2', color);
      return session.ask(`  ${glyph} ${q}${hintSuffix}${colon} `);
    },
    async confirm(question, defaultYes) {
      const glyph = paint('?', '36', color);
      const q = paint(question, '1', color);
      const mark = paint(defaultYes ? '(Y/n)' : '(y/N)', '2', color);
      const answer = await session.ask(`  ${glyph} ${q} ${mark} `);
      return parseConfirmAnswer(answer, defaultYes) ?? false;
    },
    print(line) {
      process.stdout.write(`${line}\n`);
    },
    close() {
      session.close();
    },
  };
}
