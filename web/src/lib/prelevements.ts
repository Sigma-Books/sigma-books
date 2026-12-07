// Mise en forme des prélèvements et construction de l'opération à proposer (module pur, testé sous
// `node --test`). Le serveur lit chaque montant sur le relevé, contrôle le calcul à partir des paramètres
// fiscaux du pays et décide des refus ; l'interface ne connaît ni taux ni plafond ni compte.

import type { CorpsOperation, LigneReconnue, RolePrelevement } from './api/prelevements.ts';
import { chercher, traduire } from './i18n/index.ts';

/** Motif d'abandon d'une ligne ou d'une opération ignorée (code stable), sinon le message de la saisie ou le code. */
export const messageIgnoreePrelevement = (code: string): string =>
	chercher(`releve.ignoree.${code}`) ??
	chercher(`saisie.motif.${code}`) ??
	traduire('prelevement.motif.autre');

export const libelleRolePrelevement = (role: string): string =>
	chercher(`prelevement.role.${role}`) ?? role;
export const libelleNatureOperation = (nature: string): string =>
	chercher(`prelevement.nature.${nature}`) ?? nature;
export const libelleStatutControle = (statut: string): string =>
	chercher(`prelevement.statut.${statut}`) ?? statut;
export const messageMotifControle = (motif: string): string =>
	chercher(`prelevement.motif.${motif}`) ?? traduire('prelevement.motif.autre');

/** Une ligne de l'import rattachée à une opération : prélèvement (avec son code) ou frais. */
export type Rattachement =
	| { ligne: string; sorte: 'prelevement'; code: string }
	| {
			ligne: string;
			sorte: 'frais';
	  };

export type ProblemeOperation =
	'paiement_absent' | 'code_absent' | 'ligne_en_double' | 'paiement_rattache';

/**
 * Corps d'une opération : la ligne de paiement et ses lignes rattachées (même relevé). Rien n'est calculé :
 * chaque montant est celui du relevé, lu par le serveur.
 */
export function operationDepuisChoix(
	paiement: string,
	rattachements: readonly Rattachement[]
): { ok: true; operation: CorpsOperation } | { ok: false; problemes: ProblemeOperation[] } {
	const problemes: ProblemeOperation[] = [];
	if (paiement === '') problemes.push('paiement_absent');
	const vues = new Set<string>();
	for (const r of rattachements) {
		if (r.ligne === paiement) problemes.push('paiement_rattache');
		if (vues.has(r.ligne)) problemes.push('ligne_en_double');
		vues.add(r.ligne);
		if (r.sorte === 'prelevement' && r.code.trim() === '') problemes.push('code_absent');
	}
	if (problemes.length > 0) return { ok: false, problemes: [...new Set(problemes)] };
	return {
		ok: true,
		operation: {
			paiement,
			prelevements: rattachements
				.filter((r) => r.sorte === 'prelevement')
				.map((r) => ({ code: r.code.trim(), ligne: r.ligne })),
			frais: rattachements.filter((r) => r.sorte === 'frais').map((r) => r.ligne)
		}
	};
}

/** Lignes reconnues par une règle de prélèvement et sans proposition en cours : celles qu'on peut proposer. */
export const reconnuesAProposer = (lignes: readonly LigneReconnue[]): LigneReconnue[] =>
	lignes.filter((l) => l.reconnue && l.statut === 'a_proposer');

/** Codes de prélèvement cités par les contrôles des lignes reconnues : propositions du choix de code. */
export function codesConnus(lignes: readonly LigneReconnue[]): string[] {
	const codes: string[] = [];
	for (const l of lignes)
		for (const c of l.controles) if (!codes.includes(c.code)) codes.push(c.code);
	return codes;
}

/**
 * Choisir une ligne comme paiement retire son éventuel rattachement (prélèvement ou frais) et son code : une
 * ligne n'est pas à la fois le paiement et l'une de ses lignes rattachées.
 */
export function sansRattachement<S, C>(
	sortes: Readonly<Record<string, S>>,
	codes: Readonly<Record<string, C>>,
	ligne: string
): { sortes: Record<string, S>; codes: Record<string, C> } {
	const sans = <T>(r: Readonly<Record<string, T>>): Record<string, T> =>
		Object.fromEntries(Object.entries(r).filter(([k]) => k !== ligne));
	return { sortes: sans(sortes), codes: sans(codes) };
}

export type { RolePrelevement };
