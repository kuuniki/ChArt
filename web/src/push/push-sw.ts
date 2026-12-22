// Entry point of /push-sw.js, which public/sw.js loads with importScripts.
import { pushApi } from './api.ts'
import { installPush, type WorkerScope } from './worker.ts'

installPush(self as unknown as WorkerScope, pushApi)
