// 현재 집계 기준의 완료율과 자료 상태를 프로젝트 행에 표시합니다.
import type {ProjectProgress} from '../contracts';
import {progressMetrics} from './charts/progressMetrics';

const completionMetrics = progressMetrics.filter(({key}) => key === 'verified' || key === 'reportedComplete');
const progressMetric = progressMetrics[3];

export default function ProjectCompletion({project, descriptionId, lastConfirmed}: {
 project: ProjectProgress;
 descriptionId: string;
 lastConfirmed?: boolean;
}) {
 const {total, verified, reportedComplete, inProgress, sourceErrors, sourceFreshness} = project;
 const completed = verified + reportedComplete;
 const invalid = [total, verified, reportedComplete].some(count => !Number.isSafeInteger(count) || count < 0)
  || completed > total;
 const unavailable = Boolean(sourceErrors?.length) && !lastConfirmed;
 const reason = unavailable ? '자료 확인 실패'
  : invalid ? '집계 확인 필요'
  : total === 0 ? '집계할 작업 없음'
  : undefined;
 const sourceStatus = lastConfirmed ? '마지막 확인값'
  : sourceFreshness === 'unappliedChange' ? '원문 변경 미반영'
  : sourceFreshness === 'stale' ? '원문 확인 필요'
  : undefined;
 const percent = reason ? 0 : Number(BigInt(completed) * 100n / BigInt(total));
 const label = reason ? '—' : percent === 0 && completed > 0 ? '<1%' : percent + '%';
 const description = `완료율 ${label}, 전체 ${total}개 중 ${completed}개 완료, 검증 완료 ${verified}개`;

 return <span className="project-progress">
  {!reason && <span id={descriptionId} className="sr-only">{description}{sourceStatus && ', ' + sourceStatus}</span>}
  <span className="progress-reading" aria-hidden="true">
   <span className="progress-track">
    {!reason && completionMetrics.map(({key, color}) =>
     <span key={key} style={{width: (project[key] / total * 100) + '%', backgroundColor: color}}/>
    )}
   </span>
   <strong className="progress-percent">{label}</strong>
  </span>
  <span className="progress-summary" id={reason ? descriptionId : undefined} aria-hidden={reason ? undefined : true}>
   <span>{reason ?? `완료 ${completed} / ${total}개`}</span>
   {sourceStatus && <span className="warning-text">{sourceStatus}</span>}
  </span>
  {!reason && <span className="progress-caption" aria-hidden="true">
   {completionMetrics.map(({key, label, color}) =>
    <span key={key} style={{color}}>{key === 'reportedComplete' ? '완료 보고' : label} {project[key]}</span>
   )}
   <span style={{color: progressMetric.color}}>진행 중 {inProgress}</span>
  </span>}
 </span>;
}
