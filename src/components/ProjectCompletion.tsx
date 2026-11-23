// 프로젝트 상태별 진행 막대와 완료·진행 중 비율을 표시합니다.
import type {ProjectProgress} from '../contracts';
import {progressMetrics} from './charts/progressMetrics';

const stateMetrics = progressMetrics.slice(1);
const inProgressColor = progressMetrics[3].color;

function percentLabel(count: number, total: number) {
 const percent = Number(BigInt(count) * 100n / BigInt(total));
 return percent === 0 && count > 0 ? '<1%' : percent + '%';
}

export default function ProjectCompletion({project, descriptionId, lastConfirmed}: {
 project: ProjectProgress;
 descriptionId: string;
 lastConfirmed?: boolean;
}) {
 const {total, verified, reportedComplete, inProgress, sourceErrors, sourceFreshness} = project;
 const completed = verified + reportedComplete;
 const invalid = [total, verified, reportedComplete, inProgress].some(count => !Number.isSafeInteger(count) || count < 0)
  || completed > total || inProgress > total - completed;
 const unavailable = Boolean(sourceErrors?.length) && !lastConfirmed;
 const reason = unavailable ? '자료 확인 실패'
  : invalid ? '집계 확인 필요'
  : total === 0 ? '집계할 작업 없음'
  : undefined;
 const sourceStatus = lastConfirmed ? '마지막 확인값'
  : sourceFreshness === 'unappliedChange' ? '원문 변경 미반영'
  : sourceFreshness === 'stale' ? '원문 확인 필요'
  : undefined;
 const completion = reason ? '' : percentLabel(completed, total);
 const active = reason ? '' : percentLabel(inProgress, total);
 const description = `완료율 ${completion}, 진행 중 ${active}, 전체 ${total}개 중 ${completed}개 완료, 검증 완료 ${verified}개, 진행 중 ${inProgress}개`;

 return <span className="project-progress">
  {!reason && <span id={descriptionId} className="sr-only">{description}{sourceStatus && ', ' + sourceStatus}</span>}
  <span className="progress-reading" aria-hidden="true">
   <span className="progress-track">
    {!reason && stateMetrics.map(({key, color}) =>
     <span key={key} style={{width: (project[key] / total * 100) + '%', backgroundColor: color}}/>
    )}
   </span>
   {reason ? <strong className="progress-unavailable">—</strong> : <span className="progress-percentages">
    <span className="progress-percent"><span>완료</span>{' '}<strong>{completion}</strong></span>
    <span className="progress-percent"><span>진행중</span>{' '}<strong style={inProgress > 0 ? {color: inProgressColor} : undefined}>{active}</strong></span>
   </span>}
  </span>
  <span className="progress-summary" id={reason ? descriptionId : undefined} aria-hidden={reason ? undefined : true}>
   <span>{reason ?? `완료 ${completed} / ${total}개`}</span>
   {sourceStatus && <span className="warning-text">{sourceStatus}</span>}
  </span>
  {!reason && <span className="progress-caption" aria-hidden="true">
   {stateMetrics.map(({key, label, color}) =>
    <span key={key} style={{color}}>{key === 'reportedComplete' ? '완료 보고' : label} {project[key]}</span>
   )}
  </span>}
 </span>;
}
