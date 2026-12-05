export type Next = () => Promise<void>;
export type Middleware = (next: Next) => void;

export async function compose(stack: Middleware[], terminal: Next): Promise<void> {
  let index = -1;
  const dispatch = async (i: number): Promise<void> => {
    if (i <= index) throw new Error("next called more than once");
    index = i;
    const middleware = stack[i];
    if (!middleware) return terminal();
    middleware(() => dispatch(i + 1));
  };
  await dispatch(0);
}
