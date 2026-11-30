// Export CSV des éditions de tiers affichées : mise en forme des colonnes **reçues**, sans aucun
// calcul (le serveur a calculé tranches, résiduels, soldes et totaux). Mêmes options, mêmes montants
// exacts et même neutralisation des formules que `csv.ts`. Module pur, testé sous `node --test`.

import type {
	BalanceAgee,
	BalanceAuxiliaire,
	BlocTiers,
	EditionTiers,
	EnteteEditionTiers,
	GrandLivreAuxiliaire,
	Releve
} from './api/editions-tiers.ts';
import { libelleColonne, normaliserZero } from './editions-affichage.ts';
import {
	codeTiers,
	libelleStatutLigne,
	libelleTranche,
	nomTiers,
	type Annuaire
} from './editions-tiers.ts';
import { versCsv, type Cellule, type ContexteCsv } from './csv.ts';
import { traduire } from './i18n/index.ts';

const m = (montant: string): Cellule => ({ montant: normaliserZero(montant) });
const t = traduire;

/** Contexte d'un export de tiers : celui des éditions de L2, plus l'annuaire des tiers. */
export interface ContexteCsvTiers extends ContexteCsv {
	annuaire: Annuaire;
}

/**
 * Lignes d'en-tête : dossier, devise, mode, exercice (s'il y en a un), période ou date de
 * l'édition, brouillons exclus et lignes sans tiers (si signalés), ligne vide.
 */
export function enteteCsvTiers(
	e: EnteteEditionTiers,
	aLaDate: boolean,
	c: ContexteCsvTiers
): Cellule[][] {
	const exclus = e.brouillons_exclus.desequilibres + e.brouillons_exclus.illisibles;
	const exercice = e.exercice === null ? undefined : c.exercices.find((x) => x.code === e.exercice);
	return [
		[t('csv.dossier'), c.nomDossier],
		[t('csv.devise'), c.regional.devise],
		[t('csv.mode'), e.mode === 'provisoire' ? t('csv.mode.provisoire') : t('csv.mode.definitif')],
		...(e.exercice === null
			? []
			: [
					exercice === undefined
						? [t('csv.exercice'), e.exercice]
						: [t('csv.exercice'), e.exercice, exercice.debut, exercice.fin]
				]),
		aLaDate ? [t('csv.date_edition'), e.au] : [t('csv.periode'), e.du, e.au],
		...(aLaDate ? [[t('csv.perimetre_depuis'), e.du]] : []),
		...(exclus > 0 ? [[t('csv.brouillons_exclus'), String(exclus)]] : []),
		...(e.lignes_collectives_sans_tiers > 0
			? [[t('csv.lignes_sans_tiers'), String(e.lignes_collectives_sans_tiers)]]
			: []),
		['']
	];
}

const tiersCellules = (id: string, a: Annuaire): Cellule[] => [codeTiers(id, a), nomTiers(id, a)];

export function csvBalanceAgee(b: BalanceAgee, c: ContexteCsvTiers): string {
	const tranches = b.colonnes.map((x) => libelleTranche(x, b.bornes));
	const titres = tranches.flatMap((x) => [`${x} (${t('csv.debit')})`, `${x} (${t('csv.credit')})`]);
	const colonnes = (cols: readonly { debit: string; credit: string }[]): Cellule[] =>
		cols.flatMap((x) => [m(x.debit), m(x.credit)]);
	return versCsv(
		[
			...enteteCsvTiers(b, true, c),
			[t('csv.bornes'), ...b.bornes.map(String)],
			[t('csv.compte'), t('csv.code_tiers'), t('csv.tiers'), ...titres, t('csv.solde')],
			...b.tiers.map((x) => [
				x.compte,
				...tiersCellules(x.tiers, c.annuaire),
				...colonnes(x.colonnes),
				m(x.solde)
			]),
			...b.comptes.map((x) => [x.compte, t('csv.totaux'), '', ...colonnes(x.totaux.colonnes), '']),
			['', t('csv.totaux'), '', ...colonnes(b.totaux.colonnes), ''],
			['', t('csv.soldes_debiteurs'), '', m(b.totaux.soldes_debiteurs)],
			['', t('csv.soldes_crediteurs'), '', m(b.totaux.soldes_crediteurs)]
		],
		c.options
	);
}

function lignesBlocs(blocs: readonly BlocTiers[], c: ContexteCsvTiers): Cellule[][] {
	const vide = (n: number): Cellule[] => Array.from({ length: n }, () => '');
	const lignes: Cellule[][] = [
		[
			t('csv.compte'),
			t('csv.code_tiers'),
			t('csv.tiers'),
			t('csv.date'),
			t('csv.journal'),
			t('csv.numero'),
			t('csv.date_valeur'),
			t('csv.libelle'),
			t('csv.echeance'),
			t('csv.debit'),
			t('csv.credit'),
			t('csv.solde'),
			t('csv.residuel'),
			t('csv.statut'),
			t('csv.lettres')
		]
	];
	for (const bloc of blocs) {
		const tiers = tiersCellules(bloc.tiers, c.annuaire);
		lignes.push([
			bloc.compte,
			...tiers,
			...vide(4),
			t('csv.solde_ouverture'),
			...vide(4),
			m(bloc.solde_ouverture)
		]);
		for (const l of bloc.lignes) {
			lignes.push([
				bloc.compte,
				...tiers,
				l.date,
				l.journal,
				l.numero ?? '',
				l.date_valeur_comptable ?? '',
				l.libelle,
				l.echeance,
				m(l.debit),
				m(l.credit),
				m(l.solde),
				m(l.residuel),
				libelleStatutLigne(l.statut),
				l.lettres.map((x) => x.lettre).join(' ')
			]);
		}
		lignes.push([
			bloc.compte,
			...tiers,
			...vide(4),
			t('csv.totaux_solde_final'),
			'',
			m(bloc.total_debit),
			m(bloc.total_credit),
			m(bloc.solde_final)
		]);
	}
	return lignes;
}

export function csvGrandLivreTiers(g: GrandLivreAuxiliaire, c: ContexteCsvTiers): string {
	return versCsv([...enteteCsvTiers(g, false, c), ...lignesBlocs(g.blocs, c)], c.options);
}

export function csvReleve(r: Releve, c: ContexteCsvTiers): string {
	const ouvertes = r.contenu === 'ouvertes';
	return versCsv(
		[
			...enteteCsvTiers(r, ouvertes, c),
			[t('csv.contenu'), t(`edition_tiers.contenu.${r.contenu}`)],
			...lignesBlocs(r.blocs, c)
		],
		c.options
	);
}

export function csvBalanceTiers(b: BalanceAuxiliaire, c: ContexteCsvTiers): string {
	const titres = b.colonnes.map(libelleColonne);
	return versCsv(
		[
			...enteteCsvTiers(b, false, c),
			[t('csv.compte'), t('csv.code_tiers'), t('csv.tiers'), ...titres],
			...b.lignes.map((l) => [
				l.compte,
				...tiersCellules(l.tiers, c.annuaire),
				...l.valeurs.map(m)
			]),
			...b.totaux_comptes.map((x) => [x.compte, t('csv.totaux'), '', ...x.totaux.map(m)]),
			['', t('csv.totaux'), '', ...b.totaux.map(m)]
		],
		c.options
	);
}

export function csvEditionTiers(e: EditionTiers, c: ContexteCsvTiers): string {
	switch (e.nature) {
		case 'balance-agee':
			return csvBalanceAgee(e.edition, c);
		case 'grand-livre':
			return csvGrandLivreTiers(e.edition, c);
		case 'balance':
			return csvBalanceTiers(e.edition, c);
		case 'releve':
			return csvReleve(e.edition, c);
	}
}

/** Nom de fichier sûr d'une édition de tiers (date ou fin de période, mode). */
export function nomFichierEditionTiers(nature: string, au: string, mode: string): string {
	const sur = (x: string) => x.replace(/[^A-Za-z0-9-]/g, '');
	return `tiers-${sur(nature)}-${sur(au)}-${sur(mode)}.csv`;
}
