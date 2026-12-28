import { rerun, type RunRerun } from '@lithe/plugin-sdk';

const single: RunRerun = rerun('app.run', { debug: true });
rerun(single.function, single.data, {});
// @ts-expect-error Both parameter sets are objects.
rerun(single.function, single.data, 'debug');
