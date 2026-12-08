// 데몬·프로젝트·차트·근태를 구분한 모던 다크 대시보드를 제공합니다.
import {useCallback,useEffect,useId,useLayoutEffect,useMemo,useRef,useState,type FormEvent,type Ref,type ReactNode} from 'react';
import {ArrowUpRight,ChartLine,Check,ChevronDown,ChevronRight,Clock3,Code2,Database,FolderKanban,LayoutDashboard,Loader2,MonitorDot,Plus,RefreshCw,Search,Settings2,ShieldCheck,Trash2,X} from 'lucide-react';
import type {Api,AttendanceRun,Daemon,DaemonRefreshResult,Monitor,Project,ProjectProgress,Registry,Settings,Snapshot,History,GitRefreshRecord,ProjectGitState,RefreshLog,RefreshStageId,RefreshStageTiming} from './contracts';
import {api as defaultApi} from './api';
import DailyProgressChart from './components/charts/DailyProgressChart';
import ProjectCompletion from './components/ProjectCompletion';
import ProgressChart from './components/charts/ProgressChart';
import DocumentSettings,{type DocumentSettingsRequest} from './knowledge/DocumentSettings';
import ProjectKnowledge from './knowledge/ProjectKnowledge';
import {ProjectActions,ProjectActionDialog,type ProjectAction} from './knowledge/ProjectActions';
import ProjectResume from './knowledge/ProjectResume';
import KnowledgeHistory from './knowledge/KnowledgeHistory';
import './styles/project-actions.css';
import Modal from './components/Dialog';
import ProjectOrderDialog from './components/ProjectOrderDialog';
import {knowledgeApi as defaultKnowledge,type KnowledgeApi} from './knowledge/api';
import type {ProgressSyncResult,ProjectProgressView,ProjectRefreshReview,RefreshBasisResult,RefreshSourceResult,RefreshSourcesResult} from './knowledge/contracts';
import RefreshStatus,{RefreshActions,type RefreshBasisDisplayResult,type RefreshResult,type RefreshStage} from './components/RefreshStatus';
type Page='overview'|'projects'|'monitors'|'settings';
type DashboardProject=ProjectProgress&{completionFromLastConfirmed?:true};
type DashboardSnapshot=Omit<Snapshot,'projects'>&{projects:DashboardProject[]};
const pages:{id:Page;label:string;icon:typeof LayoutDashboard}[]=[{id:'overview',label:'개요',icon:LayoutDashboard},{id:'projects',label:'프로젝트',icon:FolderKanban},{id:'monitors',label:'모니터링',icon:MonitorDot},{id:'settings',label:'설정',icon:Settings2}];
const transport:Record<string,string>={healthy:'응답 정상',slow:'응답 지연',disconnected:'연결 실패',unknown:'확인 불가'};
const activity:Record<string,string>={working:'요청 처리 중',toolRunning:'도구 실행 중',approval:'승인 대기',input:'입력 대기',idle:'대기 중',failed:'실패',unknown:'현재 활동 확인 불가'};
const taskLabels:Record<string,string>={pending:'미착수',inProgress:'진행 중',blocked:'막힘',reportedComplete:'완료 보고',verified:'검증 완료',cancelled:'취소'};
function time(value:string|null|undefined){if(!value)return '아직 확인하지 않음';const d=new Date(value);return Number.isNaN(+d)?value:d.toLocaleTimeString('ko-KR',{hour:'2-digit',minute:'2-digit',second:'2-digit',hour12:false});}
function localDate(value:string){
 const d=new Date(value);
 return [d.getFullYear(),String(d.getMonth()+1).padStart(2,'0'),String(d.getDate()).padStart(2,'0')].join('-');
}
function capturedAt(value:string){
 if(/^\d{4}-\d{2}-\d{2}$/.test(value))return value;
 const d=new Date(value);
 return Number.isNaN(+d)?value:d.toLocaleString('ko-KR',{year:'numeric',month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',hour12:false});
}
const errorMessage=(error:unknown)=>String(error).replace(/^Error: /,'');
const progressCounts=(p:ProjectProgress)=>[p.total,p.verified,p.reportedComplete,p.inProgress,p.blocked].join(':');
const scanStates:Record<string,string>={timeout:'시간 초과',delayed:'확인 지연',denied:'권한 없음',offline:'연결할 수 없음',partial:'일부 파일을 읽지 못했습니다.',invalidRoot:'폴더를 찾지 못했습니다.'};
const sourceIssue=(source:RefreshSourceResult)=>[source.name,source.reason||scanStates[source.state]||'문서 폴더를 읽지 못했습니다.'].filter(Boolean).join(' · ');
const hasSourceDiagnostics=(source:RefreshSourceResult)=>source.problems!==undefined||source.scope!==undefined;
type RefreshSelection={sourceIds:string[];officialOnly?:true;basisId?:string};

function mergeDaemonReadings(snapshot:Snapshot,view:DaemonRefreshResult['daemonView']):Daemon[]{
 if(!view||snapshot.registryRevision!==view.registryRevision)return snapshot.daemons;
 const daemons=new Map(snapshot.daemons.map(daemon=>[daemon.id,daemon]));
 for(const reading of view.daemons){
  const current=daemons.get(reading.id);
  const currentAt=Date.parse(current?.checkedAt??'');
  if(!current||Date.parse(reading.checkedAt??'')>(Number.isFinite(currentAt)?currentAt:-Infinity)){
   daemons.set(reading.id,reading);
  }
 }
 return [...daemons.values()];
}

function gitResultFields(result:ProjectGitState){
 const gitState=result.state==='unavailable'?'unavailable' as const:result.remote?.state;
 const gitIssue=gitState==='unavailable'?result.detail:gitState==='failed'?result.remote?.detail:undefined;
 return {gitState,gitRemote:result.remote,gitIssue};
}

const normalizedRefreshPath=(path:string)=>path.replaceAll('\\','/').toLowerCase();

function mergeBasisResults(previous:RefreshBasisDisplayResult[]|undefined,current:RefreshBasisResult[]|undefined,sources:RefreshSourceResult[],selectedBasis?:string){
 if(!current)return previous;
 const checked=new Set(current.map(basis=>basis.basisId));
 const displayed=current.map(basis=>{
  if(basis.status!=='failed')return basis;
  const paths=new Set(basis.retainedVersions?.flatMap(version=>version.path?[normalizedRefreshPath(version.path)]:[]));
  const targeted=selectedBasis===basis.basisId;
  const problems=sources.filter(source=>basis.sourceIds.includes(source.sourceId)).flatMap(source=>
   (source.problems??[]).filter(problem=>problem.path
    ?problem.official&&(paths.has(normalizedRefreshPath(problem.path))||(targeted&&!paths.size))
    :problem.official||targeted));
  return {...basis,problems};
 });
 return [...(previous??[]).filter(basis=>!checked.has(basis.basisId)),...displayed];
}

type HistoryRequest={projectId:string;hours:number;refreshVersion:number;attempt:number;through?:string};
type LoadedHistory=HistoryRequest&{state:'ready';history:History};
type HistoryFailure=HistoryRequest&{state:'error';message:string};
function useProjectHistory(api:Api,projectId:string|undefined,hours:number,refreshVersion:number,through?:string){
 const [results,setResults]=useState<{ready?:LoadedHistory;error?:HistoryFailure;pending?:HistoryRequest}>({});
 const [attempt,retry]=useState(0);
 useEffect(()=>{
  if(!projectId){setResults({});return;}
  let current=true;
  const request={projectId,hours,refreshVersion,attempt,through};
  setResults(old=>({ready:old.ready,pending:request}));
  void api.history(projectId,hours).then(
   history=>{if(current)setResults({ready:{...request,state:'ready',history}});},
   error=>{if(current)setResults(old=>({ready:old.ready,error:{...request,state:'error',message:errorMessage(error)}}));},
  );
  return()=>{current=false;};
 },[api,projectId,hours,attempt,refreshVersion,through]);
 const matches=(read:HistoryRequest|undefined)=>Boolean(read&&read.projectId===projectId&&read.hours===hours&&read.refreshVersion===refreshVersion&&read.attempt===attempt&&read.through===through);
 const displayed=results.ready?.projectId===projectId?results.ready:undefined;
 const error=matches(results.error)?results.error:undefined;
 const loading=Boolean(projectId&&!error&&(matches(results.pending)||!matches(displayed)));
 return {displayed,error,loading,result:error??(displayed?.hours===hours?displayed:null),retry:()=>retry(n=>n+1)};
}
type OverviewProgress={projectId:string}&({view:ProjectProgressView;error?:never}|{view?:never;error:string});
function useOverviewProgress(api:KnowledgeApi,projectId:string|undefined,refreshVersion:number){
 const [result,setResult]=useState<OverviewProgress|null>(null);
 useEffect(()=>{
  if(!projectId){setResult(null);return;}
  let current=true;
  void api.progress(projectId).then(
   view=>{if(current)setResult({projectId,view});},
   err=>{if(current)setResult(previous=>previous?.projectId===projectId&&previous.view?previous:{projectId,error:errorMessage(err)});},
  );
  return()=>{current=false;};
 },[api,projectId,refreshVersion]);
 return result?.projectId===projectId?result:null;
}
function HistoryError({message,onRetry}:{message:string;onRetry:()=>void}){
 return <div className="history-error"><p role="alert">진행 이력을 불러오지 못했습니다. {message}</p><button className="subtle-button" onClick={onRetry}>다시 조회</button></div>;
}
const daemonIsFresh=(daemon:Daemon)=>!daemon.freshness||daemon.freshness==='fresh';
const daemonName=(daemon:Daemon)=>daemon.name||daemon.id+' daemon';
function DaemonConnection({daemon}:{daemon?:Daemon}){
 const state=daemon&&daemonIsFresh(daemon)?daemon.transportState:'unknown';
 const tone=state==='healthy'?'good':state==='slow'||state==='disconnected'?'warn':'neutral';
 return <span className={'status-pill '+tone}><i/>{transport[state]??'확인 불가'}</span>;
}
function DaemonDetails({daemon}:{daemon:Daemon}){
 const fresh=daemonIsFresh(daemon);
 const currentActivity=fresh?daemon.activityState:'unknown';
 return <div className="operations-details">
  <div className="daemon-main"><span className="activity-label">{activity[currentActivity]??'현재 활동 확인 불가'}</span>{fresh&&daemon.latencyMs!==null&&<span className="latency">{Math.round(daemon.latencyMs)}<small> ms</small></span>}</div>
  {daemon.freshness==='stale'&&<p className="daemon-reason">오래된 관측 · 마지막 관측: {transport[daemon.lastKnown?.transportState??'']??'확인 불가'} · {activity[daemon.lastKnown?.activityState??'']??'확인 불가'}</p>}
  {daemon.reason&&<p className="daemon-reason">{daemon.reason}</p>}
  <footer><span><Clock3 size={13}/> {time(daemon.checkedAt)}</span></footer>
 </div>;
}
function ProjectSource({project,summary=false,current=false}:{project:ProjectProgress;summary?:boolean;current?:boolean}){
 const prefix=current?'현재 ':'';
 return <span className="project-source">
  {project.trackingBasis?<span><b>{prefix}집계 기준</b> <span>{project.trackingBasis}</span></span>:<span>{summary&&project.total>0?'연결된 작업 기준':prefix+'집계 기준 미연결'}</span>}
  {project.sourceCapturedAt&&<span><b>{prefix}자료 기준</b> <time dateTime={project.sourceCapturedAt}>{capturedAt(project.sourceCapturedAt)}</time></span>}
  {project.verified===0&&<span>검증 근거 미연결</span>}
  {Boolean(project.sourceErrors?.length)&&(summary
   ?<span className="warning-text">소스 오류 {project.sourceErrors?.length}건</span>
   :<span className="warning-text">{project.sourceErrors?.map((error,i)=><span key={i}>소스 오류: {error}</span>)}</span>)}
 </span>;
}
function elapsedAt(updatedAt:string,refreshedAt:string){
 if(/^\d{4}-\d{2}-\d{2}$/.test(updatedAt))return;
 const minutes=Math.floor((Date.parse(refreshedAt)-Date.parse(updatedAt))/60_000);
 if(!Number.isFinite(minutes)||minutes<0)return;
 if(minutes===0)return '방금 전';
 const days=Math.floor(minutes/1440);
 const hours=Math.floor(minutes/60)%24;
 return [days&&`${days}일`,hours&&`${hours}시간`,`${minutes%60}분`].filter(Boolean).join(' ')+' 전';
}
function OverviewProjectSummary({project,id,refreshedAt}:{project:ProjectProgress;id:string;refreshedAt:string}){
 const description=typeof project.description==='string'?project.description.trim():'';
 const updatedAt=project.updatedAt&&!Number.isNaN(Date.parse(project.updatedAt))?project.updatedAt:null;
 const elapsed=updatedAt?elapsedAt(updatedAt,refreshedAt):undefined;
 return <span className="project-overview-meta" id={id}>
  <span className="project-overview-description" title={description||undefined}>{description||'프로젝트 소개 미등록'}</span>
  <span className="project-overview-updated"><span>마지막 업데이트: {updatedAt?<time dateTime={updatedAt}>{capturedAt(updatedAt)}</time>:<span>미확인</span>}</span>{elapsed&&<> <span className="project-overview-elapsed">({elapsed})</span></>}</span>
 </span>;
}
function ProgressRows({projects,onSelect,onAction,selection,refreshActions,overview}:{overview?:{at:string;selectedId?:string};projects:DashboardProject[];onSelect:(p:ProjectProgress)=>void;onAction:(value:ProjectAction)=>void;selection?:{id?:string;rowRef:Ref<HTMLButtonElement>};refreshActions?:(id:string)=>ReactNode}){
 const progressId=useId();
 if(!projects.length)return <div className="empty-project"><FolderKanban size={30}/><h3>첫 프로젝트를 연결하세요.</h3><p>체크리스트와 검증 근거를 연결하면 진행상황을 확인할 수 있습니다.</p></div>;
 return <div className="project-rows">{projects.map((p,index)=>{
  const expanded=selection?.id===p.id;
  const descriptionId=progressId+'-'+index;
  const overviewId=descriptionId+'-overview';
  return <article className="project-list-item" key={p.id}><button className="project-row" type="button"
   aria-label={p.name+(overview?' 일별 진행현황 보기':' 상세 열기')}
   aria-describedby={overview?overviewId+' '+descriptionId:descriptionId}
   aria-pressed={overview?overview.selectedId===p.id:undefined}
   aria-expanded={selection?expanded:undefined}
   aria-controls={overview?'daily-progress':expanded?'project-detail':undefined}
   ref={expanded?selection?.rowRef:undefined} onClick={()=>onSelect(p)}>
  <span className="project-icon"><FolderKanban size={19}/></span>
  <span className="project-copy"><strong>{p.name}</strong>{overview?<OverviewProjectSummary project={p} id={overviewId} refreshedAt={overview.at}/>:<><span>{p.currentTask||'현재 작업 정보가 없습니다.'}</span><ProjectSource project={p} summary/></>}</span>
  <ProjectCompletion project={p} descriptionId={descriptionId} lastConfirmed={p.completionFromLastConfirmed}/>
  <span className="project-row-end">{p.blocked>0&&<span className="warning-count">막힘 {p.blocked}</span>}{overview?<ChartLine size={17} aria-hidden="true"/>:<ChevronRight size={17}/>}</span>
 </button>{refreshActions?.(p.id)}<ProjectActions project={p} onAction={onAction}/></article>;
 })}</div>;
}

const attendanceActions:Record<string,string>={checkIn:'출근',checkOut:'퇴근'};
function attendanceResult(run:AttendanceRun,action:string){
 switch(run.state){
  case 'alreadyIn':return '이미 출근';
  case 'alreadyOut':return '이미 퇴근';
  case 'recorded':return action+' 기록 완료';
  case 'uncertain':return action+' 결과 확인 필요';
  case 'failed':return action+' 실행 실패';
  case 'refused':return action+' 실행 거절';
  case 'pending':return action+' 실행 중';
  default:return action+' 결과 확인 불가';
 }
}
const attendanceKeys=['checkIn','checkOut'] as const;
type AttendanceAction=(typeof attendanceKeys)[number];
type AttendancePrompt={action:AttendanceAction;date:string;returnFocus:HTMLElement|null};
function attendanceReading(attendance:Snapshot['attendance'],key:typeof attendanceKeys[number]){
 const action=attendanceActions[key],latest=attendance.lastRunsByAction?.[key];
 const run=latest?.requestedDate===attendance.date?latest:attendance.runs.find(r=>r.action===key&&r.requestedDate===attendance.date);
 const recorded=key==='checkIn'?attendance.checkInTime:attendance.checkOutTime;
 return {action,recorded,status:run?attendanceResult(run,action):null};
}
function OperationsSummary({daemons,attendance,settings,onSettings}:{daemons:Daemon[];attendance:Snapshot['attendance'];settings:Settings;onSettings:()=>void}){
 return <section className="operations-summary" aria-label="데몬·근태 요약">
  {['A','B'].map(id=>{
   const daemon=daemons.find(d=>d.id===id);
   const label=<><Code2 size={16} aria-hidden="true"/><strong>{daemon?daemonName(daemon):id+' daemon'}</strong><DaemonConnection daemon={daemon}/></>;
   return daemon?<details className="operations-item" key={id}>
    <summary className="operations-summary-item">{label}<ChevronDown size={14} className="operations-chevron" aria-hidden="true"/></summary>
    <DaemonDetails daemon={daemon}/>
   </details>:<div className="operations-item operations-summary-item" key={id}>{label}</div>;
  })}
  <details className="operations-item">
   <summary className="operations-summary-item">
   <Clock3 size={16} aria-hidden="true"/><strong>오늘의 근태</strong>
   <span className="operations-summary-times">{attendanceKeys.map(key=>{
    const {action,recorded,status}=attendanceReading(attendance,key);
    const label=recorded?action+' '+recorded:status??action+' 기록 확인 전';
    return <span key={key}>{label}</span>;
   })}</span>
   <ChevronDown size={14} className="operations-chevron" aria-hidden="true"/>
   </summary>
   <AttendancePanel attendance={attendance} settings={settings} onSettings={onSettings}/>
  </details>
 </section>;
}
function AttendancePanel({attendance,settings,onSettings}:{attendance:Snapshot['attendance'];settings:Settings;onSettings:()=>void}){
 return <section className="operations-details attendance-panel" aria-label="오늘의 근태">
  <div className="attendance-policy"><p>{settings.attendanceEnabled?`${settings.startTime} 이상 ${settings.endTime} 미만 출근 확인`:'출근·퇴근 확인 알림 꺼짐'}</p><button className="text-button" onClick={onSettings}>근태 설정 <ChevronRight size={14}/></button></div>
  <div className="attendance-times">{attendanceKeys.map(key=>{
   const {action,recorded,status}=attendanceReading(attendance,key);
   return <div className="attendance-time" key={key}><b>{action}</b><span>{recorded??'—'}</span><small>{status??(recorded?action+' 기록 완료':'기록 확인 전')}</small></div>;
  })}</div>
  <p className="attendance-message">서버 상태: 확인 불가</p>
  {attendance.runs.length>0&&<details className="attendance-log"><summary>근태 실행 이력</summary>{attendance.runs.map(run=><p key={run.attemptId}>{run.requestedDate} · {attendanceResult(run,attendanceActions[run.action]??'근태')} · {run.state} · {run.code} · {run.message} · {run.recordDate} {run.time} · {run.result?JSON.stringify(run.result):'결과 없음'}</p>)}</details>}
 </section>;
}

const monitorKinds:Record<string,string>={checklist:'체크리스트',structuredStatus:'구조화 상태',daemon:'데몬'};
const monitorStates:Record<string,{label:string;tone:string}>={
 healthy:{label:'관측 정상',tone:'good'},slow:{label:'응답 지연',tone:'warn'},disconnected:{label:'연결 실패',tone:'warn'},
 failed:{label:'관측 실패',tone:'warn'},warning:{label:'주의 필요',tone:'warn'},disabled:{label:'관측 중지',tone:'neutral'},
 unknown:{label:'확인 불가',tone:'neutral'},
};
const timeFields=[['startTime','출근 확인 시작'],['endTime','출근 확인 종료 미만'],['checkoutTime','퇴근 확인 시작']] as const;
type TimeField=(typeof timeFields)[number][0];
function attendanceFieldErrors(settings:Settings){
 const errors:Partial<Record<TimeField,string>>={};
 for(const [key] of timeFields){
  if(!/^([01]\d|2[0-3]):[0-5]\d$/.test(settings[key]))errors[key]='시간을 00:00부터 23:59 사이로 입력해 주세요.';
 }
 if(!errors.startTime&&!errors.endTime&&settings.startTime>=settings.endTime)errors.endTime='종료 시간은 시작 시간보다 늦어야 합니다.';
 return errors;
}
export default function App({api=defaultApi,knowledge=defaultKnowledge}:{api?:Api;knowledge?:KnowledgeApi}){
 const [page,setPage]=useState<Page>('overview');const [snapshot,setSnapshot]=useState<DashboardSnapshot|null>(null);const [registry,setRegistry]=useState<Registry|null>(null);const [error,setError]=useState('');const [loadError,setLoadError]=useState('');const [subscriptionError,setSubscriptionError]=useState('');const [notice,setNotice]=useState('');const [busy,setBusy]=useState(false);const [filter,setFilter]=useState('');const [selected,setSelected]=useState<ProjectProgress|null>(null);const [form,setForm]=useState<'project'|'monitor'|null>(null);const [remove,setRemove]=useState<{entity:'project'|'monitor';item:Project|Monitor}|null>(null);const [editing,setEditing]=useState<Project|Monitor|null>(null);const [attendancePrompts,setAttendancePrompts]=useState<AttendancePrompt[]>([]);const [baseRevision,setBaseRevision]=useState<number|undefined>();const [monitorKind,setMonitorKind]=useState('checklist');const settingsDirty=useRef(false);const [settings,setSettings]=useState<Settings|null>(null);const declineRef=useRef<HTMLButtonElement>(null);
 const answeringAttendance=useRef(false);
 const attendancePrompt=attendancePrompts[0];
 const promptAction=attendancePrompt?attendanceActions[attendancePrompt.action]:'';
 const [documentsOpen,setDocumentsOpen]=useState(false);
 const [documentRequest,setDocumentRequest]=useState<DocumentSettingsRequest>();
 const [checklistRequest,setChecklistRequest]=useState<{projectId:string}>();
 const [settingsFeedback,setSettingsFeedback]=useState<{kind:'error'|'conflict'|'saved';message:string}>();
 const [settingsSaving,setSettingsSaving]=useState(false);
 const [validateTimes,setValidateTimes]=useState(false);
 const [settingsFocusRequest,setSettingsFocusRequest]=useState<{field:TimeField}>();
 const timeInputs=useRef<Partial<Record<TimeField,HTMLInputElement|null>>>({});
 const [projectAction,setProjectAction]=useState<ProjectAction|null>(null);
 const [gitRefresh,setGitRefresh]=useState(()=>new Map<string,GitRefreshRecord>());
 const [orderEditor,setOrderEditor]=useState<{registry:Registry;opener:HTMLElement}>();
 const [chartRefresh,setChartRefresh]=useState(0);
 const [refreshRun,setRefreshRun]=useState<{running:boolean;stages:RefreshStage[];showResult:boolean}>();
 const refreshing=refreshRun?.running??false;
 const [refreshResult,setRefreshResult]=useState<RefreshResult>();
 const [refreshReview,setRefreshReview]=useState<(ProjectRefreshReview&{requestId:number})>();
 const refreshSequence=useRef(0);
 const manualRefresh=useRef(false);
 const daemonViewForRefresh=useRef<DaemonRefreshResult['daemonView']>(undefined);
 const goodProjects=useRef(new Map<string,{project:ProjectProgress;sourceKey:string}>());
 const [days,setDays]=useState<7|30>(7);
 const [dailyProjectId,setDailyProjectId]=useState<string>();
 const [snapshotVersion,setSnapshotVersion]=useState(0);
 const [detailFocusRequest,setDetailFocusRequest]=useState(0);
 const detailTitle=useRef<HTMLHeadingElement>(null);
 const selectedRow=useRef<HTMLButtonElement>(null);
 const projectSearch=useRef<HTMLInputElement>(null);
 const mutationTrigger=useRef<HTMLElement>(null);
 const loadGeneration=useRef(0);
 const dashboardLoad=useRef<{result:Promise<Snapshot|undefined>;next?:Promise<Snapshot|undefined>}|null>(null);
 const load=useCallback(function load(refreshAfterPending=false):Promise<Snapshot|undefined>{
  const generation=loadGeneration.current;
  const pending=dashboardLoad.current;
  if(pending){
   if(!refreshAfterPending)return pending.result;
   pending.next??=pending.result.then(()=>{
    if(generation===loadGeneration.current)return load();
   });
   return pending.next;
  }
  const result=Promise.resolve().then(async()=>{
   if(generation!==loadGeneration.current)return;
   try{
    const [nextSnapshot,nextRegistry]=await Promise.all([api.snapshot(),api.registry()]);
    if(generation!==loadGeneration.current)return;
    const displayedProjects=nextSnapshot.projects.map<DashboardProject>(project=>{
     if(project.archived){goodProjects.current.delete(project.id);return project;}
     // 모니터 구성이 다른 등록본의 집계를 마지막 확인값으로 쓰지 않습니다.
     const sourceKey=project.progressMode==='managed'?''
      :nextRegistry.revision===nextSnapshot.registryRevision?JSON.stringify(nextRegistry.monitors
       .filter(m=>m.projectId===project.id&&m.enabled&&!m.archived&&(m.kind==='checklist'||m.kind==='structuredStatus'))
       .map(m=>[m.id,m.kind,m.source])):undefined;
     if(!project.sourceErrors?.length){
      if(sourceKey!==undefined)goodProjects.current.set(project.id,{project,sourceKey});
      return project;
     }
     const previous=goodProjects.current.get(project.id);
     const good=previous?.sourceKey===sourceKey?previous?.project:undefined;
     const sameBasis=good&&good.root===project.root&&(good.checklistPath??'')===(project.checklistPath??'')
      &&(good.trackingBasis??'')===(project.trackingBasis??'')&&(good.progressMode??'legacy')===(project.progressMode??'legacy')
      &&good.progressBasisId===project.progressBasisId&&good.progressBasisVersion===project.progressBasisVersion;
     return sameBasis?{...project,completionFromLastConfirmed:true,total:good.total,verified:good.verified,reportedComplete:good.reportedComplete,
      inProgress:good.inProgress,blocked:good.blocked,tasks:good.tasks,currentTask:good.currentTask,
      sourceCapturedAt:good.sourceCapturedAt,updatedAt:good.updatedAt}:project;
    });
    const displayed={...nextSnapshot,projects:displayedProjects,
     daemons:mergeDaemonReadings(nextSnapshot,daemonViewForRefresh.current)};
    const active=displayedProjects.filter(p=>!p.archived);
    setSnapshot(displayed);
    setSnapshotVersion(n=>n+1);
    setDailyProjectId(id=>active.some(p=>p.id===id)?id:active[0]?.id);
    setSelected(prev=>prev?(active.find(p=>p.id===prev.id)??null):null);
    setRegistry(nextRegistry);
    setLoadError('');
    setSettings(prev=>settingsDirty.current?prev:nextSnapshot.settings);
    return displayed;
   }catch(error){if(generation===loadGeneration.current)setLoadError(errorMessage(error));}
   finally{if(generation===loadGeneration.current)dashboardLoad.current=null;}
  });
  dashboardLoad.current={result};
  return result;
 },[api]);
 useEffect(()=>{let active=true;void load();const cleanup:(()=>void)[]=[];
  const register=(name:string,callback:(value:unknown)=>void)=>api.subscribe(name,callback).then(fn=>{if(active)cleanup.push(fn);else fn();});
  const openAttendancePrompt=(action:AttendanceAction)=>(value:unknown)=>{
   if(!active||!value||typeof value!=='object'||!('date' in value)||typeof value.date!=='string')return;
   const date=value.date;
   const returnFocus=document.activeElement instanceof HTMLElement?document.activeElement:null;
   setAttendancePrompts(prev=>prev.some(prompt=>prompt.action===action&&prompt.date===date)
    ?prev:[...prev,{action,date,returnFocus:prev.length?prev[0].returnFocus:returnFocus}]);
  };
  void Promise.all([
   register('dashboard-updated',()=>{if(active&&!manualRefresh.current)void load(true);}),
   register('open-settings',()=>setPage('settings')),
   register('checkin-prompt',openAttendancePrompt('checkIn')),
   register('checkout-prompt',openAttendancePrompt('checkOut')),
  ]).then(async()=>{if(active)await api.ready?.();}).catch(e=>{if(active){active=false;cleanup.splice(0).forEach(fn=>fn());setSubscriptionError('이벤트 연결에 실패했습니다: '+errorMessage(e));}});
  return()=>{active=false;loadGeneration.current++;dashboardLoad.current=null;daemonViewForRefresh.current=undefined;goodProjects.current.clear();cleanup.splice(0).forEach(fn=>fn());};
 },[api,load]);
 useLayoutEffect(()=>{if(attendancePrompt)declineRef.current?.focus();},[attendancePrompt]);
 useLayoutEffect(()=>{
  if(!settingsFocusRequest)return;
  const input=timeInputs.current[settingsFocusRequest.field];
  input?.scrollIntoView?.({block:'center'});
  input?.focus({preventScroll:true});
 },[settingsFocusRequest]);
 useLayoutEffect(()=>{
  if(!detailFocusRequest)return;
  const heading=detailTitle.current;
  heading?.focus({preventScroll:true});
  heading?.scrollIntoView?.({block:'start'});
 },[detailFocusRequest]);
 function openProject(project:ProjectProgress,checklist=false){
  setChecklistRequest(checklist?{projectId:project.id}:undefined);
  setRefreshReview(undefined);
  setSelected(project);
  setPage('projects');
  if(!checklist)setDetailFocusRequest(request=>request+1);
 }
 function closeProject(){
  setSelected(null);
  (selectedRow.current??projectSearch.current)?.focus();
 }
 const overviewProjectId=page==='overview'?dailyProjectId:undefined;
 const overviewProgress=useOverviewProgress(knowledge,overviewProjectId,chartRefresh);
 const managedChart=snapshot?.projects.find(p=>p.id===overviewProjectId)?.progressMode==='managed';
 const progressView=overviewProgress?.view;
 const hasDocumentBasis=progressView?.bases.some(basis=>basis.kind!=='legacy');
 const documentChart=progressView&&(managedChart||hasDocumentBasis)?progressView:null;
 const showObservedChart=Boolean(overviewProgress&&!managedChart&&!documentChart);
 // 날짜 축은 조회한 시점의 기간·종료일과 함께 유지합니다.
 const chartToday=useMemo(()=>localDate(snapshot?.now??new Date().toISOString()),[dailyProjectId,days,chartRefresh]);
 const dailyHistory=useProjectHistory(api,showObservedChart?overviewProjectId:undefined,days*24,chartRefresh,chartToday);
 const refreshChart=()=>setChartRefresh(n=>n+1);
 const chartRefreshDisabled=busy||refreshing;
 const managedDetail=page==='projects'&&selected?.progressMode==='managed';
 const detailProgress=useOverviewProgress(knowledge,managedDetail?selected?.id:undefined,chartRefresh);
 const detailHistory=useProjectHistory(api,page==='projects'&&!managedDetail?selected?.id:undefined,24,chartRefresh);
 async function perform(action:()=>Promise<unknown>,message?:string){setBusy(true);setError('');try{await action();if(message)setNotice(message);await load(true);return true;}catch(e){setError(String(e).replace(/^Error: /,''));return false;}finally{setBusy(false);}}
 async function answerAttendance(answer:boolean){
  if(!attendancePrompt||answeringAttendance.current)return;
  const {action,date}=attendancePrompt;
  answeringAttendance.current=true;
  await perform(async()=>{
   try{
    const result=await (action==='checkIn'?api.answerCheckin(answer,date):api.answerCheckout(answer,date));
    setAttendancePrompts(prev=>prev.filter(prompt=>prompt!==attendancePrompt));
    if(result.attendanceError){
     setNotice('');
     setError(`${promptAction} 실행 실패: ${result.attendanceError}`);
     return;
    }
    if(result.expired)setNotice(`${date} ${promptAction} 확인이 만료되어 실행되지 않았습니다.`);
    else if(result.answer??answer)setNotice(`${promptAction} 실행 결과를 확인해 주세요.`);
    else setNotice(`${date} ${promptAction} 알림을 거절했습니다.`);
   }finally{answeringAttendance.current=false;}
  });
 }
 async function refreshWorkspace(projectId?:string,selection?:RefreshSelection){
  if(manualRefresh.current||busy)return;
  manualRefresh.current=true;
  const generation=loadGeneration.current;
  const previous=new Map((snapshot?.projects??[]).map(p=>[p.id,progressCounts(p)]));
  const report:RefreshLog={projectId,sourceIds:selection?.sourceIds,basisId:selection?.basisId,entries:[]};
  const checkGit=selection?undefined:api.checkProjectGit;
  const checkDaemon=!projectId&&!selection;
  const preview=knowledge.readonlyPreview===true;
  const stageIds:RefreshStageId[]=[...(preview?[]:['documents','progress'] as const),'screen'];
  if(checkDaemon)stageIds.push('daemon');
  if(checkGit)stageIds.push('git');
  let stages:RefreshStage[]=stageIds.map(id=>({id,status:'waiting'}));
  let displayedRoots:Map<string,string>|undefined;
  const gitById=new Map<string,{root:string;result:ProjectGitState}>();
  const checks:Promise<unknown>[]=[];
  const isCurrent=()=>generation===loadGeneration.current;
  function publishStages(){
   if(isCurrent())setRefreshRun({running:true,stages,showResult:displayedRoots!==undefined});
  }
  function updateStage(id:RefreshStageId,status:RefreshStage['status'],elapsedMs?:number,detail?:string){
   stages=stages.map(stage=>stage.id===id?{id,status,elapsedMs,detail}:stage);
   publishStages();
  }
  async function runStage<T>(id:RefreshStageId,action:()=>Promise<T>,warning?:(value:T)=>string|undefined):Promise<PromiseSettledResult<T>>{
   const start=performance.now();
   updateStage(id,'running');
   try{
    const value=await action();
    const detail=warning?.(value);
    updateStage(id,detail?'warning':'completed',Math.round(performance.now()-start),detail);
    return {status:'fulfilled',value};
   }catch(reason){
    updateStage(id,'warning',Math.round(performance.now()-start),errorMessage(reason));
    return {status:'rejected',reason};
   }
  }
  publishStages();
  try{
   const git=checkGit?runStage('git',async()=>{
    const projects=snapshot?.projects??(await api.registry()).projects;
    return Promise.all(projects.filter(p=>!p.archived&&(!projectId||p.id===projectId)).map(async project=>{
     let result:ProjectGitState;
     try{result=await checkGit(project.id,true);}
     catch(error){result={state:'unavailable',checkedAt:new Date().toISOString(),detail:errorMessage(error)};}
     const diagnosis=result.state==='unavailable'?result:result.remote;
     if(diagnosis&&(diagnosis.state==='unavailable'||diagnosis.state==='failed')){
      report.entries.push({category:'git',state:diagnosis.state,projectId:project.id,projectName:project.name,
       ref:result.remote?.ref,message:diagnosis.detail});
     }
     gitById.set(project.id,{root:project.root,result});
     if(!isCurrent())return;
     if(displayedRoots?.get(project.id)===project.root)setRefreshResult(previous=>previous&&{
      ...previous,projects:previous.projects.map(row=>row.projectId===project.id?{...row,...gitResultFields(result)}:row),
     });
     setGitRefresh(previous=>{
      const next=new Map(previous);
      const old=previous.get(project.id);
      const sameRemote=old?.root===project.root&&(result.state==='unavailable'||
       ((result.upstream??result.remoteBase)===old.lastSuccess?.remote.ref&&result.upstreamIdentity===old.lastSuccess?.identity));
      const lastSuccess=result.remote?.state==='ok'?{remote:result.remote,identity:result.upstreamIdentity}:sameRemote?old?.lastSuccess:undefined;
      next.set(project.id,{root:project.root,result,lastSuccess});
      return next;
     });
    }));
   },()=>{
    const warnings=report.entries.filter(entry=>entry.category==='git');
    if(warnings.length)return `${warnings.length}개 프로젝트의 Git 상태를 확인하지 못했습니다.`;
   }).then(outcome=>{
    if(outcome.status==='rejected')report.entries.push({category:'git',state:'failed',message:errorMessage(outcome.reason)});
   }):Promise.resolve();
   const daemon=checkDaemon?runStage('daemon',async()=>{
    const response=await api.refresh();
    const value=response&&typeof response==='object'?response as DaemonRefreshResult:undefined;
    if(value?.daemonView&&isCurrent()){
     const {daemonView}=value;
     daemonViewForRefresh.current=daemonView;
     setSnapshot(previous=>previous?{...previous,daemons:mergeDaemonReadings(previous,daemonView)}:previous);
    }
    return value;
   },value=>{
    if(value?.pollState==='delayed')return '다른 데몬 확인 작업이 진행 중입니다.';
    return value?.daemonIssues?.map(issue=>[issue.daemonId&&`데몬 ${issue.daemonId}`,issue.message||'상태를 확인하지 못했습니다.'].filter(Boolean).join(' · ')).join(' / ')||undefined;
   }).then(outcome=>{
    if(outcome.status==='rejected'){
     report.entries.push({category:'daemon',state:'failed',message:errorMessage(outcome.reason)});
    }else{
     if(outcome.value?.pollState==='delayed')report.entries.push({category:'daemon',state:'delayed',message:'다른 데몬 확인 작업이 진행 중입니다.'});
     report.entries.push(...(outcome.value?.daemonIssues??[]));
    }
   }):Promise.resolve();
   checks.push(git,daemon);
   const sourceResult:PromiseSettledResult<RefreshSourcesResult>=preview?{status:'fulfilled',value:{sources:[]}}:
    await runStage('documents',()=>knowledge.execute<RefreshSourcesResult>('refresh_project_sources',{projectId:projectId??null,...selection}),value=>
     value.sources.some(source=>source.state!=='online')?'일부 문서 원본을 확인하지 못했습니다.':undefined);
   const sourcesChecked=sourceResult.status==='fulfilled'?sourceResult.value.sources:[];
   const observationId=sourceResult.status==='fulfilled'?sourceResult.value.observationId:undefined;
   report.observationId=observationId;
   report.documentTimings=sourceResult.status==='fulfilled'?sourceResult.value.documentTimings:undefined;
   const sourceFailures=sourcesChecked.filter(source=>source.state!=='online');
   for(const source of sourceFailures)report.entries.push({category:'documents',state:source.state,source});
   if(sourceResult.status==='rejected'){
    report.entries.push({category:'documents',state:'failed',message:errorMessage(sourceResult.reason)});
   }
   if(generation!==loadGeneration.current)return;
   const successfulSourceIds=[...new Set(sourcesChecked.filter(source=>source.state==='online').map(source=>source.sourceId))];
   let progressSync:ProgressSyncResult|undefined;
   let progressSyncError:string|undefined;
   if(!preview&&(observationId||successfulSourceIds.length)){
    const outcome=await runStage('progress',()=>knowledge.execute<ProgressSyncResult>('sync_project_progress',{
     projectId:projectId??null,successfulSourceIds,...(observationId?{observationId}:{}),
    }),value=>{
     if(value.historyError)return '진행 이력을 기록하지 못했습니다.';
     if(value.projects.some(project=>project.error||project.basisResults?.some(basis=>basis.status==='failed'||basis.status==='review'))){
      return '일부 진행 기준의 원문이나 변경 내용을 확인해 주세요.';
     }
    });
    if(outcome.status==='fulfilled')progressSync=outcome.value;
    else progressSyncError=errorMessage(outcome.reason);
   }else if(!preview)updateStage('progress','skipped',undefined,'반영할 원문 확인 결과가 없습니다.');
   if(progressSyncError)report.entries.push({category:'progress',state:'failed',message:progressSyncError});
   for(const project of progressSync?.projects??[]){
    if(project.error)report.entries.push({category:'progress',state:'failed',projectId:project.projectId,message:project.error});
    const projectName=snapshot?.projects.find(item=>item.id===project.projectId)?.name;
    for(const basis of project.basisResults??[]){
     if(basis.status!=='failed'&&basis.status!=='review')continue;
     report.entries.push({category:'progress',state:basis.status,projectId:project.projectId,projectName,
      basisId:basis.basisId,basisName:basis.name,sourceIds:basis.sourceIds,message:basis.reason??undefined});
    }
   }
   if(generation!==loadGeneration.current)return;
   const affected=projectId?[projectId]:selection?[...new Set([
    ...sourcesChecked.flatMap(source=>source.projectIds),
    ...(refreshResult?.sourceWarnings??[]).filter(source=>selection.sourceIds.includes(source.sourceId)).flatMap(source=>source.projectIds),
    ...(progressSync?.projects??[]).filter(project=>project.basisResults?.length||project.updatedTasks||project.appliedDocuments||project.error).map(project=>project.projectId),
   ])]:[];
   const screen=await runStage('screen',async()=>{
    const changes=selection&&!affected.length?Promise.resolve({value:{projects:[] as ProjectRefreshReview[]}}):
     knowledge.execute<{projects:ProjectRefreshReview[]}>('project_refresh_changes',{projectIds:affected})
      .then(value=>({value}),error=>({error}));
    const latest=await load(true);
    if(latest&&isCurrent())refreshChart();
    return {latest,changesResult:await changes};
   },({latest,changesResult})=>!latest?'최신 대시보드를 읽지 못했습니다.':
    'error' in changesResult?'참고 자료를 읽지 못했습니다.':undefined);
   if(screen.status==='rejected')throw screen.reason;
   const {latest,changesResult}=screen.value;
   if(generation!==loadGeneration.current)return;
   const issues:string[]=[];
   if(sourceResult.status==='rejected')issues.push('문서 폴더 확인 실패. '+errorMessage(sourceResult.reason));
   if(progressSyncError)issues.push('진행률 자동 반영 실패. '+progressSyncError);
   const historyErrors=[sourceResult.status==='fulfilled'?sourceResult.value.historyError:undefined,
    ...sourcesChecked.map(source=>source.historyError),progressSync?.historyError];
   for(const historyError of new Set(historyErrors)){
    if(!historyError)continue;
    issues.push('진행 이력 기록 실패. '+historyError);
    report.entries.push({category:'progress',state:'historyFailed',message:historyError});
   }
   if('error' in changesResult){
    issues.push('참고 자료 조회 실패. '+errorMessage(changesResult.error));
    report.entries.push({category:'documents',state:'reviewReadFailed',message:errorMessage(changesResult.error)});
   }
   if(!latest){
    const message='최신 대시보드를 읽지 못했습니다.';
    issues.push(message);
    report.entries.push({category:'refresh',state:'snapshotFailed',message});
   }
   const reviews='value' in changesResult?changesResult.value.projects:[];
   const legacyFailures=sourceFailures.filter(s=>!hasSourceDiagnostics(s));
   for(const source of legacyFailures.filter(s=>!s.projectIds.length))issues.push(sourceIssue(source));
   const sourceWarnings=sourceFailures.filter(hasSourceDiagnostics);
   const shownProjects=(latest?.projects??snapshot?.projects??[])
    .filter(p=>!p.archived&&(!projectId&&!selection||affected.includes(p.id)));
   const rows=shownProjects.map(p=>{
     const failures=legacyFailures.filter(s=>s.projectIds.includes(p.id));
     const snapshotIssues=latest?(p.sourceErrors??[]):['최신 집계를 읽지 못했습니다.'];
     for(const message of new Set(latest?p.sourceErrors??[]:[])){
      report.entries.push({category:'progress',state:'snapshotSourceFailed',projectId:p.id,projectName:p.name,message});
     }
     const documentIssues=!selection&&sourceResult.status==='rejected'?['문서 폴더를 확인하지 못했습니다.']:[];
     const prior=previous.get(p.id);
     const synced=progressSync?.projects.find(result=>result.projectId===p.id);
     const gitRead=gitById.get(p.id);
     const previousRow=selection?refreshResult?.projects.find(row=>row.projectId===p.id):undefined;
     const gitFields=gitRead?.root===p.root?gitResultFields(gitRead.result):
      {gitState:previousRow?.gitState,gitRemote:previousRow?.gitRemote,gitIssue:previousRow?.gitIssue};
     const syncAffected=synced&&(synced.basisResults?.length||synced.updatedTasks||synced.appliedDocuments||synced.error);
     return {projectId:p.id,name:p.name,review:'value' in changesResult?reviews.find(r=>r.projectId===p.id):previousRow?.review,
      updated:Boolean(latest&&prior&&progressCounts(p)!==prior)||(!syncAffected&&Boolean(previousRow?.updated)),
      updatedTasks:syncAffected?synced.updatedTasks:previousRow?.updatedTasks,
      appliedDocuments:syncAffected?synced.appliedDocuments:previousRow?.appliedDocuments,
      syncIssue:synced?.error?'진행률 자동 반영 실패. '+synced.error:syncAffected?undefined:previousRow?.syncIssue,
      basisResults:mergeBasisResults(previousRow?.basisResults,synced?.basisResults,sourcesChecked,selection?.officialOnly?selection.basisId:undefined),
      ...gitFields,
      issues:[...new Set([...snapshotIssues,...documentIssues,...failures.map(sourceIssue)])],
      delayed:!snapshotIssues.length&&!documentIssues.length&&failures.length>0&&failures.every(s=>s.state==='delayed')};
    });
   setRefreshResult(last=>{
    if(!projectId&&!selection)return {issues,preview,projects:rows,sourceWarnings};
    const mergedRows=new Map(last?.projects.map(row=>[row.projectId,row]));
    for(const row of rows)mergedRows.set(row.projectId,row);
    const mergedWarnings=new Map(last?.sourceWarnings?.map(source=>[source.sourceId,source]));
    if(!selection?.officialOnly&&sourceResult.status==='fulfilled'){
     for(const sourceId of selection?.sourceIds??[])mergedWarnings.delete(sourceId);
     for(const source of sourcesChecked)if(source.state==='online')mergedWarnings.delete(source.sourceId);
     for(const source of sourceWarnings){
      const old=mergedWarnings.get(source.sourceId);
      mergedWarnings.set(source.sourceId,projectId&&old?.scope==='global'?{
       ...source,projectIds:[...new Set([...old.projectIds,...source.projectIds])],
      }:source);
     }
    }
    return {issues:selection?(last?.issues??[]):issues,preview,projects:[...mergedRows.values()],sourceWarnings:[...mergedWarnings.values()],retryIssues:selection?issues:undefined};
   });
   displayedRoots=new Map(shownProjects.map(project=>[project.id,project.root]));
   publishStages();
  }catch(e){
   const message=errorMessage(e);
   report.entries.push({category:'refresh',state:'failed',message});
   if(generation===loadGeneration.current)setRefreshResult(last=>selection&&last?{...last,retryIssues:[message]}:{projects:[],issues:[message]});
  }finally{
   await Promise.allSettled(checks);
   stages=stages.map(stage=>stage.status==='waiting'?{...stage,status:'skipped'}:stage);
   report.stages=stages.flatMap(({id,status,elapsedMs}):RefreshStageTiming[]=>
    status==='waiting'||status==='running'?[]:[{id,status,elapsedMs}]);
   if(!preview){
    void api.writeRefreshLog?.(report).catch(()=>console.warn('DevDock 갱신 로그를 저장하지 못했습니다.'));
   }
   manualRefresh.current=false;
   if(isCurrent()){
    daemonViewForRefresh.current=undefined;
    setRefreshRun({running:false,stages,showResult:true});
   }
  }
 }
 function openSourceSettings(source:RefreshSourceResult){
  setPage('settings');
  setSelected(null);
  setDocumentsOpen(true);
  setDocumentRequest({sourceId:source.sourceId,location:source.location??'local',existingOnly:true});
 }
 function openRefreshReview(projectId:string){
  const project=snapshot?.projects.find(p=>p.id===projectId&&!p.archived);
  const review=refreshResult?.projects.find(r=>r.projectId===projectId)?.review;
  if(!project||!review)return;
  setFilter('');
  openProject(project);
  setRefreshReview({...review,requestId:++refreshSequence.current});
 }
 async function onRefreshApplied(projectId:string){
  const latest=await load(true);
  if(latest)refreshChart();
  try{
   const {projects}=await knowledge.execute<{projects:ProjectRefreshReview[]}>('project_refresh_changes',{projectIds:[projectId]});
   const review=projects.find(p=>p.projectId===projectId);
   setRefreshResult(previous=>previous?{...previous,projects:previous.projects.map(p=>p.projectId===projectId?{...p,review}:p)}:previous);
   if(review)setRefreshReview(previous=>previous?.projectId===projectId?{...review,requestId:previous.requestId}:previous);
  }catch(e){setError('남은 참고 자료를 읽지 못했습니다. '+errorMessage(e));}
 }
 function projectRefreshActions(projectId:string){
  const result=refreshResult?.projects.find(p=>p.projectId===projectId);
  if(!result)return null;
  const current=snapshot?.projects.find(p=>p.id===projectId)?.progressBasisId;
  const basis=result.basisResults?.find(b=>b.basisId===current)?.status;
  const notice=basis==='failed'?'공식 원문 확인 실패 · 마지막 반영값':basis==='review'?'변경 검토 필요':undefined;
  return notice||result.review?.documents.length||result.issues.length||result.syncIssue||result.gitState==='failed'?<div className="project-actions">
   {notice&&<span className="warning-text">{notice}</span>}
   <RefreshActions result={result} disabled={refreshing||busy} onReview={openRefreshReview} onRetry={id=>void refreshWorkspace(id)}/>
  </div>:null;
 }
 const projects=useMemo(()=>snapshot?.projects.filter(p=>!p.archived&&p.name.toLocaleLowerCase().includes(filter.toLocaleLowerCase()))??[],[snapshot,filter]);
 const activeProjects=snapshot?.projects.filter(p=>!p.archived)??[];const monitors=registry?.monitors.filter(m=>!m.archived)??[];
 const dailyProject=activeProjects.find(p=>p.id===dailyProjectId);
 const shownDays=dailyHistory.displayed?dailyHistory.displayed.hours/24:undefined;
 const dailyData=dailyHistory.displayed?.history.dailyProgress;
 const dailyPoints=useMemo(()=>dailyData?.filter(p=>p.projectId===dailyProjectId)??[],[dailyData,dailyProjectId]);
 const projectHistory=detailHistory.result?.state==='ready'?detailHistory.result.history.progress:undefined;
 const title=pages.find(p=>p.id===page)?.label??'개요';
 const progressHistory=useMemo(()=>projectHistory?.filter(p=>p.projectId===selected?.id).sort((a,b)=>Date.parse(a.at)-Date.parse(b.at))??[],[projectHistory,selected?.id]);
 const latestProgress=progressHistory.at(-1);
 const actionGit=projectAction&&gitRefresh.get(projectAction.project.id);
 async function submitForm(e:FormEvent<HTMLFormElement>){e.preventDefault();const data=new FormData(e.currentTarget);const id=editing?.id??crypto.randomUUID();const project=form==='project';const value=project?{...editing,id,name:String(data.get('name')),root:String(data.get('root')),checklistPath:String(data.get('checklistPath')||''),description:String(data.get('description')??'').trim()}:{...editing,id,name:String(data.get('name')),kind:String(data.get('kind')),source:String(data.get('source')),projectId:String(data.get('projectId')||''),enabled:editing&&'enabled' in editing?editing.enabled:true};const ok=await perform(()=>api.mutate({entity:project?'project':'monitor',action:'upsert',value},baseRevision),'등록했습니다.');if(ok){setForm(null);setEditing(null);}}
 const timeErrors=settings&&validateTimes?attendanceFieldErrors(settings):{};
 async function save(e:FormEvent){
  e.preventDefault();
  if(!settings||settingsSaving)return;
  const errors=attendanceFieldErrors(settings);
  const first=timeFields.find(([key])=>errors[key]);
  setSettingsFeedback(undefined);
  if(first){
   setValidateTimes(true);
   setSettingsFocusRequest({field:first[0]});
   return;
  }
  setValidateTimes(false);
  setSettingsSaving(true);
  try{
   await api.saveSettings(settings);
   settingsDirty.current=false;
   await load(true);
   setSettingsFeedback({kind:'saved',message:'설정을 저장했습니다.'});
  }catch(e){
   const message=errorMessage(e);
   const conflict=/^(settings )?revision conflict$/i.test(message.trim());
   setSettingsFeedback({kind:conflict?'conflict':'error',message:conflict?'다른 곳에서 설정이 먼저 변경되었습니다. 최신 설정을 불러온 뒤 다시 저장해 주세요. ('+message+')':message});
   if(conflict)void load(true);
  }finally{setSettingsSaving(false);}
 }
 async function reloadSettings(){
  if(settingsSaving)return;
  setSettingsSaving(true);
  try{
   const latest=await api.snapshot();
   settingsDirty.current=false;
   setSettings(latest.settings);
   setSettingsFeedback(undefined);
   setValidateTimes(false);
  }catch(e){setSettingsFeedback({kind:'conflict',message:'최신 설정을 불러오지 못했습니다. '+errorMessage(e)});}
  finally{setSettingsSaving(false);}
 }
 return <div className="app-shell"><aside className="sidebar"><div className="brand"><div className="brand-mark"><Code2 size={23}/></div><span>DevDock</span></div><nav aria-label="주요 탐색">{pages.map(p=><button key={p.id} aria-current={page===p.id?'page':undefined} className={page===p.id?'selected':''} onClick={()=>{setPage(p.id);setSelected(null);setFilter('');}}><p.icon size={18}/><span>{p.label}</span>{p.id==='projects'&&<small>{activeProjects.length}</small>}</button>)}</nav><div className="sidebar-bottom"><div className="local-tag"><span className="local-dot"/>로컬 워크스페이스</div><div className="version">DevDock <span>v0.1.0</span></div></div></aside>
 <div className="main-shell"><header className="topbar"><div className="breadcrumb">워크스페이스 <ChevronRight size={13}/><strong>{title}</strong></div><div className="topbar-actions"><span className="sync"><i/>{snapshot?'화면 갱신 '+time(snapshot.now):'연결 확인 중'}</span><button className="icon-button" aria-label="지금 확인" title="데몬과 프로젝트 자료 새로고침" disabled={busy||refreshing} onClick={()=>void refreshWorkspace()}><RefreshCw size={16} className={refreshing?'spin':''} aria-hidden="true"/></button><div className="profile">D</div></div></header>
 <main><div className="page-heading"><div><div className="eyebrow">{new Date(snapshot?.now??Date.now()).toLocaleDateString('ko-KR',{year:'numeric',month:'long',day:'numeric',weekday:'long'})}</div><h1>{page==='overview'?'워크스페이스 개요':title}</h1><p>{page==='overview'?'프로젝트의 흐름과 지금 필요한 확인을 한곳에서 살펴보세요.':page==='projects'?'현재 작업과 검증 근거를 구분해 진행상황을 확인합니다.':page==='monitors'?'프로젝트에 필요한 관측 항목을 연결하고 관리합니다.':'근태 확인 시간과 로컬 연결을 관리합니다.'}</p></div>{(page==='overview'||page==='projects'||page==='monitors')&&<button className="primary-button" onClick={e=>{mutationTrigger.current=e.currentTarget;setBaseRevision(registry?.revision);setEditing(null);setMonitorKind('checklist');setForm(page==='monitors'?'monitor':'project');}}><Plus size={16}/>{page==='monitors'?'항목 추가':'프로젝트 연결'}</button>}</div>
 {(refreshing||refreshResult)&&<RefreshStatus running={refreshing} stages={refreshRun?.stages??[]} result={refreshing&&!refreshRun?.showResult?undefined:refreshResult} disabled={busy||refreshing} onDismiss={()=>{setRefreshResult(undefined);setRefreshRun(undefined);}}
  onReview={openRefreshReview} onRetry={id=>void refreshWorkspace(id)} onSourceSettings={openSourceSettings}
  onRetrySource={source=>void refreshWorkspace(undefined,{sourceIds:[source.sourceId]})}
  onRetryBasis={(id,basis)=>void refreshWorkspace(id,{sourceIds:basis.sourceIds,basisId:basis.basisId,officialOnly:true})}
  showActions={page==='settings'||page==='monitors'||(page==='projects'&&Boolean(filter))}/>}
 {snapshot?.verificationMode&&<div className="alert notice" role="status">검증 모드입니다. 실제 근태와 자동 시작 설정을 변경하지 않습니다.</div>}
 {subscriptionError&&<div className="alert error" role="alert">{subscriptionError}</div>}
 {loadError&&<div className="alert error" role="alert"><ShieldCheck size={17}/><span>{loadError}</span><button className="icon-button" aria-label="조회 오류 닫기" onClick={()=>setLoadError('')}><X size={15}/></button></div>}
 {error&&<div className="alert error" role="alert"><ShieldCheck size={17}/><span>{error}</span><button className="icon-button" aria-label="오류 닫기" onClick={()=>setError('')}><X size={15}/></button></div>}
 {notice&&<div className="alert notice" role="status"><Check size={16}/><span>{notice}</span><button className="icon-button" aria-label="알림 닫기" onClick={()=>setNotice('')}><X size={15}/></button></div>}
 {!snapshot&&!loadError&&<div className="loading"><Loader2 className="spin"/>워크스페이스를 불러오는 중입니다.</div>}
 {page==='overview'&&snapshot&&<>
  <OperationsSummary daemons={snapshot.daemons} attendance={snapshot.attendance} settings={snapshot.settings} onSettings={()=>setPage('settings')}/>
  <section className="panel project-panel" aria-labelledby="overview-projects-title">
   <div className="section-heading">
    <div><h2 id="overview-projects-title">프로젝트 진행상황</h2><p>연결 {activeProjects.length}개 · 확인 필요 {activeProjects.filter(p=>p.blocked>0||p.sourceErrors?.length).length}개</p></div>
    <button className="text-button" onClick={()=>setPage('projects')}>전체 보기 <ArrowUpRight size={15}/></button>
   </div>
   <ProgressRows overview={{at:snapshot.now,selectedId:dailyProjectId}} projects={activeProjects} onAction={setProjectAction} onSelect={project=>setDailyProjectId(project.id)} refreshActions={projectRefreshActions}/>
  </section>
  <section className="panel daily-panel" id="daily-progress" aria-labelledby="daily-title">
   <div className="section-heading">
    <div><h2 id="daily-title">프로젝트 일별 진행현황</h2><p>각 날짜의 마지막 작업 개수입니다. 새로고침할 때 갱신합니다.</p></div>
    {dailyProject&&<div className="daily-controls">
     <select aria-label="진행현황 프로젝트" value={dailyProjectId} onChange={e=>setDailyProjectId(e.target.value)}>
      {activeProjects.map(p=><option key={p.id} value={p.id}>{p.name}</option>)}
     </select>
     {showObservedChart&&<><select aria-label="진행현황 기간" value={days} onChange={e=>setDays(e.target.value==='30'?30:7)}><option value={7}>최근 7일</option><option value={30}>최근 30일</option></select>
     <button type="button" className="subtle-button" aria-label="일별 차트 새로고침" disabled={chartRefreshDisabled} onClick={()=>void refreshWorkspace(dailyProject.id)}><RefreshCw size={14}/>새로고침</button></>}
    </div>}
   </div>
   {dailyProject?<div className="daily-panel-content">
    <h3 className="daily-selected">{dailyProject.name}</h3>
    <ProjectSource project={dailyProject} current/>
    {documentChart?<KnowledgeHistory key={dailyProject.id+':'+(dailyProject.progressBasisId??'legacy')} api={knowledge} project={dailyProject} progress={documentChart} refreshVersion={chartRefresh} refreshing={chartRefreshDisabled} onRefresh={()=>void refreshWorkspace(dailyProject.id)}/>
     :managedChart&&overviewProgress?.error?<HistoryError message={overviewProgress.error} onRetry={refreshChart}/>
     :<>
      {dailyHistory.error&&<HistoryError message={(shownDays?`최근 ${shownDays}일 표시 중 · `:'')+dailyHistory.error.message} onRetry={dailyHistory.retry}/>}
      {shownDays&&dailyHistory.displayed?.through
       ?<>
        <p className="daily-request-status" role={dailyHistory.loading?'status':undefined}>
         {dailyHistory.loading
          ?`최근 ${shownDays}일 표시 중 · ${shownDays===days?'새로고침 중':`최근 ${days}일 불러오는 중`}`
          :`최근 ${shownDays}일 · ${dailyHistory.displayed.through} 기준`}
        </p>
        <DailyProgressChart key={dailyProject.id} points={dailyPoints} days={shownDays} today={dailyHistory.displayed.through} projectName={dailyProject.name}/>
       </>
       :<div className="daily-chart-placeholder">{!dailyHistory.error&&<p role="status">일별 진행 기록을 불러오는 중입니다.</p>}</div>}
     </>}
   </div>:<div className="empty-project"><FolderKanban size={24}/><h3>연결된 프로젝트가 없습니다.</h3><p>프로젝트를 연결하면 일별 진행 기록을 볼 수 있습니다.</p></div>}
  </section>
 </>}
 {page==='projects'&&snapshot&&<>
  <div className="list-toolbar"><div className="search"><Search size={16}/><input ref={projectSearch} aria-label="프로젝트 검색" placeholder="프로젝트 검색" value={filter} onChange={e=>setFilter(e.target.value)}/></div><div className="source-actions"><span className="small">총 {projects.length}개 프로젝트</span><button type="button" className="subtle-button" disabled={!registry||activeProjects.length<2} onClick={e=>{if(registry)setOrderEditor({registry,opener:e.currentTarget});}}>순서 변경</button></div></div>
  <section className="panel" aria-labelledby="projects-title"><h2 className="sr-only" id="projects-title">프로젝트 목록</h2><ProgressRows projects={projects} onAction={setProjectAction} onSelect={openProject} selection={{id:selected?.id,rowRef:selectedRow}} refreshActions={projectRefreshActions}/></section>
  {selected&&<section className="panel detail" id="project-detail" aria-labelledby="project-detail-title">
   <div className="section-heading">
    <div><h2 id="project-detail-title" tabIndex={-1} ref={detailTitle}>{selected.name}</h2><p>{selected.root}</p></div>
    <div className="detail-actions">
     <button className="subtle-button" onClick={e=>{mutationTrigger.current=e.currentTarget;setBaseRevision(registry?.revision);setEditing(registry?.projects.find(p=>p.id===selected.id)??selected);setForm('project');}}>프로젝트 수정</button>
     <button className="danger-button" onClick={e=>{mutationTrigger.current=e.currentTarget;setBaseRevision(registry?.revision);setRemove({entity:'project',item:selected});}}>프로젝트 제거</button>
     <button className="icon-button" aria-label="상세 닫기" onClick={closeProject}><X size={17}/></button>
    </div>
   </div>
   <ProjectActions project={selected} onAction={setProjectAction}/>
   <ProjectKnowledge key={selected.id} api={knowledge} project={selected} refreshVersion={snapshotVersion} checklistRequest={checklistRequest?.projectId===selected.id?checklistRequest:undefined} refreshReview={refreshReview?.projectId===selected.id?refreshReview:undefined} onRefreshApplied={()=>void onRefreshApplied(selected.id)}><div className="detail-summary"><span>전체 {selected.total}개</span><span className={selected.verified?'good-text':undefined}>검증 완료 {selected.verified}</span><span>완료 보고 {selected.reportedComplete}</span><span>진행 중 {selected.inProgress}</span><span>막힘 {selected.blocked}</span></div>
   <div className="detail-source"><ProjectSource project={selected}/></div>
   {selected.tasks.length?<ul className="task-list">{selected.tasks.map(t=><li key={t.id}><span className={'task-dot '+t.state}/><span>{t.title}</span><small>{t.verified?'검증 완료':taskLabels[t.state]??t.state}{t.verificationEvidence?.map(e=><span key={e.id}> · {e.kind} · {e.reference} · {e.success?'성공':'실패'} · {e.subjectRevision} · {e.verifiedAt}</span>)}</small></li>)}</ul>:<p className="empty-copy">연결된 상세 작업 목록이 없습니다.</p>}
   <h3 className="detail-subheading">프로젝트 진행 추이</h3>
   {managedDetail
    ?detailProgress?.view
     ?<KnowledgeHistory key={selected.id+':'+(selected.progressBasisId??'')} api={knowledge} project={selected} progress={detailProgress.view} refreshVersion={chartRefresh} refreshing={chartRefreshDisabled} onRefresh={()=>void refreshWorkspace(selected.id)}/>
     :detailProgress?.error?<HistoryError message={detailProgress.error} onRetry={refreshChart}/>:<p role="status">진행 이력을 불러오는 중입니다.</p>
    :detailHistory.result?.state==='error'?<HistoryError message={detailHistory.result.message} onRetry={detailHistory.retry}/>
    :!detailHistory.result?<p className="empty-copy" role="status">진행 이력을 불러오는 중입니다.</p>
    :latestProgress?<><div className="detail-summary"><span>전체 작업 {latestProgress.total}</span><span>검증 완료 {latestProgress.verified}</span><span>완료 보고 {latestProgress.reportedComplete}</span><span>진행 중 {latestProgress.inProgress??'미기록'}</span></div><ProgressChart points={progressHistory}/>{progressHistory.some((p,i)=>i>0&&p.total!==progressHistory[i-1].total)&&<p className="empty-copy">전체 작업 수 변경: {progressHistory.filter((p,i)=>i>0&&p.total!==progressHistory[i-1].total).map(p=>`${time(p.at)} (${p.total}개)`).join(' · ')}</p>}<p className="empty-copy">변경이 기록된 시점만 표시합니다. 수치는 비율이 아닌 작업 개수입니다.</p></>
    :<p className="empty-copy">프로젝트 진행 이력이 아직 없습니다.</p>}
   <h3 className="detail-subheading">현재 Codex 계획</h3>{snapshot.daemons.some(d=>d.plan?.length)?snapshot.daemons.filter(d=>d.plan?.length).map(d=><div key={d.id}><span className="small">{d.name} · 프로젝트 연결 근거를 별도로 확인하세요.</span><ul className="task-list">{d.plan.map((p,i)=><li key={i}><span className={'task-dot '+p.status}/><span>{p.step}</span><small>{taskLabels[p.status]??p.status}</small></li>)}</ul></div>):<p className="empty-copy">관측된 현재 요청의 계획이 없습니다.</p>}
  </ProjectKnowledge></section>}
 </>}
 {page==='monitors'&&registry&&<section className="panel">
  <div className="section-heading"><div><h2>등록한 모니터 <span className="count">{monitors.length}</span></h2><p>항목 제거는 원본 프로젝트나 세션을 삭제하지 않습니다.</p></div></div>
  {monitors.length?<div className="monitor-list">{monitors.map(m=>{
   const daemon=m.enabled&&m.kind==='daemon'?snapshot?.daemons.find(item=>item.id===m.source):undefined;
   const observation=daemon?{state:daemon.transportState,value:daemon.latencyMs,unit:'ms',reason:daemon.reason,checkedAt:daemon.checkedAt}:
    snapshot?.monitorStatuses?.[m.id];
   const status=monitorStates[observation?.state??'unknown']??monitorStates.unknown;
   return <div className="monitor-row" key={m.id}>
    <div className="monitor-symbol"><MonitorDot size={19}/></div>
    <div className="monitor-copy">
     <strong>{m.name}</strong><span>{monitorKinds[m.kind]??'기타 모니터'}</span>
     {observation?.reason&&<span>{observation.reason}</span>}
     <details className="monitor-details"><summary>관측 상세</summary><p>종류: {m.kind} · 원본: {m.source}</p>{observation&&<p>상태 코드: {observation.state}{observation.value!==null&&<> · 관측값: {observation.value} {observation.unit}</>} · 점검: {time(observation.checkedAt)}</p>}</details>
    </div>
    <div className="monitor-badges"><span className="status-pill neutral">{m.enabled?'사용 중':'일시 중지'}</span><span className={'status-pill '+status.tone}><i/>{status.label}</span></div>
    <div className="monitor-actions">
     <button className="subtle-button" aria-label={m.name+' 수정'} onClick={e=>{mutationTrigger.current=e.currentTarget;setBaseRevision(registry?.revision);setEditing(m);setMonitorKind(m.kind);setForm('monitor');}}>수정</button>
     <button className="icon-button" aria-label={m.name+' 제거'} onClick={e=>{mutationTrigger.current=e.currentTarget;setBaseRevision(registry?.revision);setRemove({entity:'monitor',item:m});}}><Trash2 size={17}/></button>
    </div>
   </div>;
  })}</div>:<div className="empty-project"><MonitorDot size={28}/><h3>필요한 관측 항목을 추가하세요.</h3><p>체크리스트 또는 구조화 상태 파일을 연결할 수 있습니다.</p></div>}
 </section>}
 {page==='settings'&&settings&&<>
  <form className="settings-layout" noValidate onChangeCapture={()=>{settingsDirty.current=true;if(settingsFeedback?.kind==='saved')setSettingsFeedback(undefined);}} onSubmit={save}>
   <section className="panel settings-panel">
    <div className="section-heading"><div><h2>출퇴근 확인</h2><p>출근과 퇴근은 매일 한 번씩 확인하며, 실행을 선택하면 기록합니다.</p></div><Clock3 size={18}/></div>
    <label className="toggle-row"><span><strong>출근·퇴근 확인 알림</strong><small>{settings.startTime||'미설정'} 이상 {settings.endTime||'미설정'} 미만 출근 확인, {settings.checkoutTime||'미설정'} 이후 하루 한 번 퇴근 확인</small></span><input type="checkbox" checked={settings.attendanceEnabled} disabled={settingsSaving} onChange={e=>setSettings({...settings,attendanceEnabled:e.target.checked})}/></label>
    <div className="time-inputs">{timeFields.map(([key,label])=><div className="settings-time" key={key}>
     <label htmlFor={'settings-'+key}>{label}</label>
     <input id={'settings-'+key} type="time" ref={node=>{timeInputs.current[key]=node;}} value={settings[key]} disabled={settingsSaving}
      aria-invalid={timeErrors[key]?true:undefined} aria-describedby={timeErrors[key]?'settings-error-'+key:undefined}
      onChange={e=>setSettings({...settings,[key]:e.target.value})}/>
     {timeErrors[key]&&<small className="settings-field-error" id={'settings-error-'+key}>{timeErrors[key]}</small>}
    </div>)}</div>
    <label className="field">기존 스마트원 실행 스크립트<input placeholder="smartone-attendance.ps1 경로" value={settings.smartoneScript} disabled={settingsSaving} onChange={e=>setSettings({...settings,smartoneScript:e.target.value})}/><small>기존 계정 설정을 사용하며 DevDock에 비밀번호를 복사하지 않습니다.</small></label>
    <div className="settings-note"><ShieldCheck size={17}/><span>실행 결과가 불명확할 때는 스마트원 화면에서 기록을 확인하세요.</span></div>
   </section>
   <section className="panel settings-panel">
    <div className="section-heading"><div><h2>시작과 데이터</h2><p>이 컴퓨터의 사용자 설정으로 저장합니다.</p></div><Database size={18}/></div>
    <label className="toggle-row"><span><strong>Windows 로그인 시 시작</strong><small>트레이에서 시작하고 설정한 출퇴근 알림을 확인합니다.</small></span><input type="checkbox" checked={settings.autostartEnabled} disabled={settingsSaving} onChange={e=>setSettings({...settings,autostartEnabled:e.target.checked})}/></label>
    <label className="field">원시 관측 보존 기간<select value={settings.retentionDays} disabled={settingsSaving} onChange={e=>setSettings({...settings,retentionDays:Number(e.target.value)})}><option value={7}>7일</option><option value={14}>14일</option><option value={30}>30일</option></select></label>
    <div className="settings-note">데몬과 프로젝트 자료는 새로고침할 때 확인합니다.</div>
   </section>
   <div className="settings-footer" aria-busy={settingsSaving}>
    {settingsFeedback&&<p className={settingsFeedback.kind==='saved'?'knowledge-status':'settings-field-error'} role={settingsFeedback.kind==='saved'?'status':'alert'}>{settingsFeedback.message}</p>}
    {settingsFeedback?.kind==='conflict'&&<button type="button" className="subtle-button" disabled={settingsSaving} onClick={()=>void reloadSettings()}>최신 설정 불러오기</button>}
    <button className="primary-button" disabled={busy||settingsSaving} type="submit"><Check size={16}/>{settingsSaving?'설정 저장 중…':'설정 저장'}</button>
   </div>
  </form>
  <section className="panel document-settings-panel">
   <div className="section-heading"><div><h2>문서와 작업기록</h2><p>핸드오버와 NAS 문서 연결을 관리합니다.</p></div><button type="button" className="subtle-button" aria-expanded={documentsOpen} onClick={()=>{setDocumentRequest(undefined);setDocumentsOpen(v=>!v);}}>문서 연결 설정</button></div>
   {documentsOpen&&<DocumentSettings api={knowledge} projects={activeProjects} refreshVersion={snapshotVersion} editorRequest={documentRequest} onEditorRequestHandled={()=>setDocumentRequest(undefined)}/>}
  </section>
 </>}
 <footer className="main-footer"><span><ShieldCheck size={13}/> 관측한 사실과 검증 근거를 기준으로 표시합니다.</span><span>로컬 저장 · {Intl.DateTimeFormat().resolvedOptions().timeZone||'시스템 로컬 시간'}</span></footer></main></div>
 {form&&<Modal title={editing?(form==='project'?'프로젝트 수정':'모니터 수정'):(form==='project'?'프로젝트 연결':'모니터링 항목 추가')} returnFocus={mutationTrigger.current} onClose={()=>setForm(null)}><form onSubmit={submitForm}>{error&&<p className="alert error">{error}</p>}<label className="field">이름<input name="name" defaultValue={editing?.name??''} required autoFocus placeholder={form==='project'?'프로젝트 이름':'모니터링 항목 이름'}/></label>{form==='project'?<><label className="field">프로젝트 소개<input name="description" maxLength={120} defaultValue={editing&&'description' in editing?editing.description??'':''} placeholder="프로젝트가 하는 일을 한 줄로 입력"/></label><label className="field">프로젝트 폴더<input name="root" defaultValue={editing&&'root' in editing?editing.root:''} required placeholder="프로젝트의 전체 경로"/></label><label className="field">체크리스트 파일<input name="checklistPath" defaultValue={editing&&'checklistPath' in editing?editing.checklistPath:''} placeholder="선택 사항 · Markdown 파일 경로"/></label></>:<><label className="field">종류<select name="kind" value={monitorKind} onChange={e=>setMonitorKind(e.target.value)}><option value="checklist">체크리스트</option><option value="structuredStatus">구조화 상태</option><option value="daemon">데몬</option></select></label><label className="field">{monitorKind==='daemon'?<>데몬 대상<select name="source" defaultValue={editing&&'source' in editing?editing.source:'A'}><option value="A">A</option><option value="B">B</option></select></>:<>소스 경로<input name="source" defaultValue={editing&&'source' in editing?editing.source:''} required placeholder="파일 경로"/></>}</label><label className="field">프로젝트<select name="projectId" required={monitorKind!=='daemon'} defaultValue={editing&&'projectId' in editing?editing.projectId??'':''}><option value="">프로젝트 선택</option>{activeProjects.map(p=><option key={p.id} value={p.id}>{p.name}</option>)}</select></label></>}<div className="modal-actions"><button type="button" className="subtle-button" onClick={()=>setForm(null)}>취소</button><button className="primary-button" disabled={busy} type="submit">{editing?'저장':'연결'}</button></div></form></Modal>}
 {remove&&<Modal title={remove.entity==='project'?'프로젝트 제거':'모니터링 항목 제거'} returnFocus={mutationTrigger.current} onClose={()=>setRemove(null)}>{error&&<p className="alert error">{error}</p>}<p className="modal-copy">{remove.item.name} 항목을 목록에서 제거합니다. 원본 파일과 프로젝트는 보존합니다.</p><div className="modal-actions"><button className="subtle-button" autoFocus onClick={()=>setRemove(null)}>취소</button><button className="danger-button" disabled={busy} onClick={()=>void perform(()=>api.mutate({entity:remove.entity,action:'remove',id:remove.item.id},baseRevision),'항목을 제거했습니다.').then(ok=>{if(ok)setRemove(null);})}>{remove.entity==='project'?'목록에서 제거':'항목 제거'}</button></div></Modal>}
 {orderEditor&&<ProjectOrderDialog api={api} registry={orderEditor.registry} returnFocus={orderEditor.opener} onClose={()=>setOrderEditor(undefined)}
  onSaved={async()=>{await load(true);setNotice('프로젝트 순서를 저장했습니다.');setOrderEditor(undefined);}}/>}
 {projectAction?.action==='resume'?<ProjectResume key={projectAction.project.id} api={knowledge} value={projectAction}
  checkGit={api.checkProjectGit} refresh={actionGit?.root===projectAction.project.root?actionGit:undefined} onClose={()=>setProjectAction(null)}/>
 :projectAction&&<ProjectActionDialog key={projectAction.project.id+projectAction.action} api={knowledge} value={{...projectAction,action:projectAction.action}}
  onClose={()=>setProjectAction(null)}
  onSettings={request=>{setProjectAction(null);setPage('settings');setDocumentsOpen(true);setDocumentRequest(request);}}
  onProgressSettings={projectId=>{
   const project=activeProjects.find(p=>p.id===projectId);
   if(!project)return;
   setProjectAction(null);
   setFilter('');
   openProject(project,true);
  }}/>}
 {attendancePrompt&&<Modal key={`${attendancePrompt.action}:${attendancePrompt.date}`} title={`스마트원 ${promptAction}을 실행할까요.`} returnFocus={attendancePrompt.returnFocus} onClose={()=>void answerAttendance(false)}>
  {error&&<p className="alert error">{error}</p>}
  <div className="prompt-icon"><Clock3 size={25}/></div>
  <p className="modal-copy">{attendancePrompt.date} {promptAction}을 기록할 수 있습니다. 실행을 선택하면 실제 스마트원 {promptAction}이 처리됩니다.</p>
  <p className="small">현재 기록은 {snapshot?.attendance.message||'서버 상태 확인 필요'}입니다.</p>
  <div className="modal-actions">
   <button ref={declineRef} className="subtle-button" onClick={()=>void answerAttendance(false)}>오늘은 안 함</button>
   <button className="primary-button" disabled={busy} onClick={()=>void answerAttendance(true)}>실행</button>
  </div>
 </Modal>}

 </div>;
}
