// 화면과 네이티브 코어 사이의 데이터 계약을 정의합니다.
import type {RefreshDocumentTiming,RefreshSourceResult,SourceSpan} from './knowledge/contracts';
export interface Settings {schemaVersion:number;revision:number;attendanceEnabled:boolean;startTime:string;endTime:string;checkoutTime:string;smartoneScript:string;autostartEnabled:boolean;retentionDays:number}
export interface Task {id:string;projectId:string;title:string;state:string;revision:string;parentId?:string;scope?:string;verified?:boolean;verificationEvidence?:{id:string;kind:string;success:boolean;subjectRevision:string;reference:string;verifiedAt?:string}[]}
export interface Project {id:string;name:string;root:string;description?:string;checklistPath?:string;archived?:boolean;trackingBasis?:string|null;sourceCapturedAt?:string|null}
export interface ProjectProgress extends Project {total:number;verified:number;reportedComplete:number;inProgress:number;blocked:number;updatedAt:string|null;currentTask:string;tasks:Task[];sourceErrors?:string[];progressMode?:'legacy'|'managed';progressBasisId?:string;progressBasisVersion?:number;sourceFreshness?:string}
export interface Monitor {id:string;projectId?:string;name:string;kind:string;source:string;enabled:boolean;archived?:boolean}
export interface Daemon {id:string;name:string;transportState:string;activityState:string;latencyMs:number|null;checkedAt:string|null;lastActivityAt:string|null;reason:string;plan:{step:string;status:string}[];identity?:string;freshness?:'fresh'|'stale'|'unavailable';lastKnown?:{transportState:string;activityState:string;latencyMs:number|null;checkedAt:string|null}|null}
export interface Activity {id:string;daemonId:string;threadId?:string;turnId?:string;type:string;message:string;at:string}
export interface AttendanceRun {attemptId:string;requestedDate:string;action:string;state:string;code:string|null;recordDate:string|null;time:string|null;message:string;result:Record<string,unknown>|null}
export interface Attendance {date:string;state:string;checkInTime:string|null;checkOutTime:string|null;lastCode:string|null;message:string;policy:{startTime:string;endTime:string;checkoutTime:string};runs:AttendanceRun[];serverState?:string;lastRunsByAction?:{checkIn:AttendanceRun|null;checkOut:AttendanceRun|null}}
export interface Snapshot {verificationMode?:boolean;now:string;registryRevision:number;daemons:Daemon[];projects:ProjectProgress[];attendance:Attendance;events:Activity[];settings:Settings;monitorStatuses?:Record<string,{state:string;value:number|null;unit:string|null;reason:string;checkedAt:string|null}>}
export interface DailyProgressPoint {projectId:string;date:string;at:string;total:number;verified:number;reportedComplete:number;inProgress?:number|null;trackingBasis?:string|null;sourceCapturedAt?:string|null;origin?:'observed'|'reconstructed'|'correction';basisVersion?:number;coverage?:string;sourceSpans?:SourceSpan[];approvedCurrent?:boolean;segmentId?:string;boundary?:'scopeChanged'|'scopeUnknown'}
export interface History {monitorId:string;points:{at:string;latencyMs:number|null;state:string}[];progress:{at:string;projectId:string;total:number;verified:number;reportedComplete:number;inProgress?:number|null}[];dailyProgress?:DailyProgressPoint[]}
export interface Registry {schemaVersion:number;revision:number;projects:Project[];monitors:Monitor[];tasks:Task[];evidence:unknown[]}
interface AttendancePromptResult {expired?:boolean;date?:string;answer?:boolean;attendanceError?:string}
export interface RemoteGitState {state:'ok'|'failed'|'unconfigured';ref?:string;head?:string;checkedAt:string;detail?:string}
export interface ProjectGitState {state:'ready'|'unavailable';branch?:string;head?:string;dirty?:boolean;upstream?:string;remoteBase?:string;upstreamIdentity?:string;checkedAt:string;detail?:string;remote?:RemoteGitState}
export interface GitRefreshRecord {root:string;result:ProjectGitState;lastSuccess?:{remote:RemoteGitState;identity?:string}}
export interface RefreshLogEntry {
 category:'documents'|'git'|'daemon'|'progress'|'refresh';
 phase?:'official'|'references';
 state:string;
 message?:string;
 projectId?:string;
 projectName?:string;
 daemonId?:string;
 basisId?:string;
 basisName?:string;
 sourceIds?:string[];
 ref?:string;
 source?:RefreshSourceResult;
}
export type RefreshStageId='documents'|'progress'|'screen'|'references'|'daemon'|'git';
export type RefreshStageOutcome='completed'|'warning'|'skipped';
export interface RefreshStageTiming {id:RefreshStageId;status:RefreshStageOutcome;elapsedMs?:number}
export interface DaemonRefreshResult {
 pollState?:'completed'|'delayed';
 daemonIssues?:RefreshLogEntry[];
 daemonView?:Pick<Snapshot,'registryRevision'|'daemons'>;
}
export interface RefreshLog {
 runId?:string;
 screenReadyMs?:number;
 projectId?:string;
 sourceIds?:string[];
 basisId?:string;
 observationId?:string;
 stages?:RefreshStageTiming[];
 documentTimings?:RefreshDocumentTiming[];
 entries:RefreshLogEntry[];
}
export interface Api {ready?():Promise<unknown>;snapshot():Promise<Snapshot>;registry():Promise<Registry>;mutate(operation:unknown,expectedRevision?:number):Promise<unknown>;saveSettings(settings:Settings):Promise<unknown>;history(monitorId:string,hours:number):Promise<History>;attendance(action:string):Promise<unknown>;answerCheckin(answer:boolean,promptDate:string):Promise<AttendancePromptResult>;answerCheckout(answer:boolean,promptDate:string):Promise<AttendancePromptResult>;setAutostart(enabled:boolean):Promise<unknown>;refresh():Promise<unknown>;writeRefreshLog?(report:RefreshLog):Promise<void>;checkProjectGit?(projectId:string,remote:boolean):Promise<ProjectGitState>;subscribe(name:string,callback:(value:unknown)=>void):Promise<()=>void>}
