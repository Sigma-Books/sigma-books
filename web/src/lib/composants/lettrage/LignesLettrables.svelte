<!--
	Lignes d'un tiers ou d'un compte lettrable : sélection, écart indicatif, lettrage « au
	kilomètre » (un appel pour N lignes, partiel admis), résultat, lettres et dé-lettrage.

	Le serveur décide de tout : conditions, imputation, résiduels, lettre, date, refus. Les montants
	sont des chaînes décimales exactes ; l'écart n'est qu'un repère de lecture. Le composant lit
	lui-même ses pages (curseur du serveur) et se relit après chaque mutation.
	Sources d'ergonomie : voir la description de la PR (Tryton move.py:2073-2181, OCA
	account_account_reconcile.py:50-98 et :146-198, Odoo account_move_views.xml:188-191 et :348).

	Le filtre « lignes ouvertes » est celui du SERVEUR (`ouvertes=true`, résiduel non nul : Odoo
	`account_move_views.xml:348`, « With residual ») ; les lettrages rendus sont ceux des lignes
	rendues, donc un lettrage dont toutes les lignes sont soldées (lettrage total) ne se voit, et ne
	se rompt, qu'avec « Afficher aussi les lignes soldées » (choix Sigma). Libellé et échéance de
	chaque ligne viennent de l'API (Tryton `move_line_list_reconcile.xml:8-10` : `description_used`,
	`maturity_date` ; Odoo `account_move_views.xml:188` : `date_maturity`).
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		AVERTISSEMENT_NON_ROMPABLE,
		lettrer,
		lireLettrageCompte,
		lireLettrageTiers,
		rompre,
		type LectureLettrage,
		type LettrageCree
	} from '#lib/api/lettrage.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import ListeLettres from '#lib/composants/lettrage/ListeLettres.svelte';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { chercher, traduire } from '#lib/i18n/index.ts';
	import {
		aDeuxCotes,
		baculerTout,
		basculer,
		cleLigne,
		ecartSelection,
		fusionnerPages,
		lignesChoisies,
		LIGNES_PAR_PAGE,
		refsDe,
		selectionRestante
	} from '#lib/lettrage.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		cible: { nature: 'tiers' | 'compte'; id: Uuid };
		/** Première page, déjà lue par le chargement de la page. */
		lecture: LectureLettrage;
		/** Noms des tiers du dossier, par identifiant. */
		noms: ReadonlyMap<string, string>;
		/** Masquage seulement : le serveur refuse le lettrage hors des rôles admis. */
		peutLettrer: boolean;
	}

	let { cabinet, dossier, regional, cible, lecture, noms, peutLettrer }: Props = $props();

	// Ce composant est recréé pour chaque cible (`{#key}` de la page) : l'état initial est celui
	// de la première page, relue ensuite par `relire`.
	// svelte-ignore state_referenced_locally
	let comptes = $state(lecture.comptes);
	// svelte-ignore state_referenced_locally
	let suivant = $state<string | null>(lecture.suivant);
	let selection = $state<Set<string>>(new Set());
	let avecSoldees = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let erreurLecture = $state<ErreurApi | null>(null);
	let resultat = $state<LettrageCree | null>(null);
	let zoneMessage = $state<HTMLElement>();

	const toutes = $derived(comptes.flatMap((c) => c.lignes));

	/** Le filtre change : la lecture repart de la première page (les lignes et lettrages rendus changent). */
	async function changerFiltre(soldees: boolean): Promise<void> {
		avecSoldees = soldees;
		await relire();
	}
	const choisies = $derived(lignesChoisies(toutes, selection));
	const ecart = $derived(ecartSelection(choisies));
	const nomDuTiers = (id: string | null): string =>
		id === null ? '' : (noms.get(id) ?? `${id.slice(0, 8)}…`);

	function lire(apres?: string): Promise<LectureLettrage> {
		// Seules les lignes ouvertes, filtrées par le serveur, sauf demande contraire.
		const page = {
			limite: LIGNES_PAR_PAGE,
			ouvertes: !avecSoldees,
			...(apres === undefined ? {} : { apres })
		};
		return cible.nature === 'tiers'
			? lireLettrageTiers(api, cabinet, dossier, cible.id, page)
			: lireLettrageCompte(api, cabinet, dossier, cible.id, page);
	}

	/** Relit la première page : les résiduels et les lettres viennent du serveur. */
	async function relire(): Promise<void> {
		erreurLecture = null;
		try {
			const page = await lire();
			comptes = page.comptes;
			suivant = page.suivant;
			selection = selectionRestante(
				selection,
				page.comptes.flatMap((c) => c.lignes)
			);
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurLecture = e;
		}
	}

	async function chargerSuite(): Promise<void> {
		if (suivant === null) return;
		enCours = true;
		erreurLecture = null;
		try {
			const page = await lire(suivant);
			comptes = fusionnerPages(comptes, page.comptes);
			suivant = page.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurLecture = e;
		} finally {
			enCours = false;
		}
	}

	async function surLettrer(): Promise<void> {
		erreur = null;
		resultat = null;
		enCours = true;
		try {
			resultat = await lettrer(api, cabinet, dossier, refsDe(choisies));
			selection = new Set();
			await relire();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
			// Ligne soldée, lettrage déjà fait : les résiduels affichés sont périmés.
			if (e.statut === 409) await relire();
		} finally {
			enCours = false;
			zoneMessage?.focus();
		}
	}

	async function surRompre(lettrage: string, motif: string): Promise<ErreurApi | null> {
		erreur = null;
		resultat = null;
		try {
			await rompre(api, cabinet, dossier, lettrage, motif);
			await relire();
			return null;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			if (e.statut === 409) await relire();
			return e;
		}
	}

	function avertissement(code: string): string {
		return code === AVERTISSEMENT_NON_ROMPABLE
			? traduire('lettrage.avertissement.lettrage_non_rompable')
			: (chercher(`lettrage.avertissement.${code}`) ?? traduire('lettrage.avertissement.inconnu'));
	}

	const lienEcriture = (id: string) =>
		resolve(`ecriture/?cabinet=${cabinet}&dossier=${dossier}&ecriture=${id}`);
	const lienEcheances = (id: string) =>
		resolve(`echeancier/?cabinet=${cabinet}&dossier=${dossier}&ecriture=${id}`);
</script>

<section aria-labelledby="titre-lignes">
	<h2 id="titre-lignes">Lignes {cible.nature === 'tiers' ? 'du tiers' : 'du compte'}</h2>

	<div bind:this={zoneMessage} tabindex="-1">
		{#if erreur}
			<MessageMetier {erreur} contexte="Le lettrage n’a pas été enregistré." />
		{/if}
		{#if erreurLecture}
			<MessageMetier erreur={erreurLecture} contexte="Les lignes n’ont pas pu être relues." />
		{/if}
		{#if resultat}
			<div class="message message-succes" role="status">
				<p>
					Lettrage <strong class="mono">{resultat.lettre}</strong> enregistré le
					{afficherDate(resultat.date, regional)} sur le compte
					<span class="mono">{resultat.compte.numero}</span> :
					{resultat.total
						? 'toutes ses lignes sont soldées (lettrage total).'
						: 'lettrage partiel : au moins une ligne garde un résiduel.'}
				</p>
				<ul>
					{#each resultat.liens as lien (`${lien.debit.ecriture}:${lien.debit.position}/${lien.credit.ecriture}:${lien.credit.position}`)}
						<li>
							Lien de {afficherMontant(lien.montant, regional)}
							{regional.devise}
						</li>
					{/each}
					{#each resultat.lignes as l (cleLigne(l))}
						<li>
							Ligne <span class="mono">{l.numero}</span> n° {l.position} : résiduel
							{afficherMontant(l.residuel, regional)}
							{regional.devise}
						</li>
					{/each}
				</ul>
			</div>
			{#each resultat.avertissements as a (a)}
				<div class="message message-avertissement" role="alert"><p>{avertissement(a)}</p></div>
			{/each}
		{/if}
	</div>

	<div class="barre-actions">
		<label class="choix-bom">
			<input
				type="checkbox"
				checked={avecSoldees}
				disabled={enCours}
				onchange={(e) => changerFiltre(e.currentTarget.checked)}
			/>
			Afficher aussi les lignes soldées
		</label>
	</div>

	{#if peutLettrer}
		<div class="message" role="status" aria-live="polite" id="ecart-indicatif">
			<p>
				{choisies.length}
				{choisies.length > 1 ? 'lignes choisies' : 'ligne choisie'} : débit
				{afficherMontant(ecart.debit, regional)}, crédit {afficherMontant(ecart.credit, regional)}
				({regional.devise}).
				{#if ecart.cote === 'aucun'}
					Écart indicatif : nul.
				{:else}
					Écart indicatif : {afficherMontant(ecart.difference, regional)}
					{regional.devise} de plus au {ecart.cote === 'debit' ? 'débit' : 'crédit'}.
				{/if}
			</p>
			<p class="aide">
				Repère de lecture seulement : le serveur impute les montants, peut lettrer partiellement et
				recalcule les résiduels ; il refuse ce qui n’est pas admis.
			</p>
		</div>
		<div class="barre-actions">
			<!-- Désactivation par présentation seulement : elle ne remplace pas le contrôle du serveur (422 `lettrage_sens_manquant`). -->
			<button
				type="button"
				class="bouton"
				disabled={enCours || choisies.length < 2 || !aDeuxCotes(choisies)}
				aria-describedby="ecart-indicatif"
				onclick={surLettrer}
			>
				Lettrer les lignes choisies
			</button>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={enCours || selection.size === 0}
				onclick={() => (selection = new Set())}
			>
				Vider la sélection
			</button>
		</div>
	{/if}

	{#if comptes.length === 0}
		<p>
			{avecSoldees
				? 'Aucune ligne validée sur un compte lettrable pour cette sélection.'
				: 'Aucune ligne ouverte pour cette sélection. Cochez « Afficher aussi les lignes soldées » pour voir les lignes soldées et leurs lettrages (le dé-lettrage s’y trouve).'}
		</p>
	{/if}

	{#each comptes as c (c.compte.id)}
		{@const affichees = c.lignes}
		{@const cles = affichees.map(cleLigne)}
		<div class="defilement" role="region" aria-label={`Lignes du compte ${c.compte.numero}`}>
			<table class="table-edition">
				<caption>Compte {c.compte.numero}</caption>
				<thead>
					<tr>
						{#if peutLettrer}
							<th scope="col">
								<input
									type="checkbox"
									aria-label={`Choisir toutes les lignes affichées du compte ${c.compte.numero}`}
									checked={cles.length > 0 && cles.every((k) => selection.has(k))}
									disabled={cles.length === 0}
									onchange={(e) =>
										(selection = baculerTout(selection, cles, e.currentTarget.checked))}
								/>
							</th>
						{/if}
						<th scope="col">Date</th>
						<th scope="col">Écriture</th>
						<th scope="col">N°</th>
						<th scope="col">Libellé</th>
						{#if cible.nature === 'compte'}<th scope="col">Tiers</th>{/if}
						<th scope="col" class="num">Débit</th>
						<th scope="col" class="num">Crédit</th>
						<th scope="col" class="num">Résiduel</th>
						<th scope="col">Lettres</th>
						<th scope="col">Échéance</th>
					</tr>
				</thead>
				<tbody>
					{#each affichees as l (cleLigne(l))}
						{@const cle = cleLigne(l)}
						<tr>
							{#if peutLettrer}
								<td>
									<input
										type="checkbox"
										aria-label={`Choisir la ligne ${l.position} de l’écriture ${l.numero}`}
										checked={selection.has(cle)}
										onchange={() => (selection = basculer(selection, cle))}
									/>
								</td>
							{/if}
							<td>{afficherDate(l.date, regional)}</td>
							<td><a class="mono" href={lienEcriture(l.ecriture)}>{l.numero}</a></td>
							<td>{l.position}</td>
							<td><bdi>{l.libelle}</bdi></td>
							{#if cible.nature === 'compte'}<td>{nomDuTiers(l.tiers)}</td>{/if}
							<td class="num">{l.sens === 'debit' ? afficherMontant(l.montant, regional) : ''}</td>
							<td class="num">{l.sens === 'credit' ? afficherMontant(l.montant, regional) : ''}</td>
							<td class="num">{afficherMontant(l.residuel, regional)}</td>
							<td class="mono">{l.lettres.join(', ')}</td>
							<td>
								{#if l.echeance !== null}
									{afficherDate(l.echeance, regional)}
									<a href={lienEcheances(l.ecriture)}>Détail</a>
								{:else}
									<span class="aide">—</span>
								{/if}
							</td>
						</tr>
					{:else}
						<tr>
							<td colspan="10">Aucune ligne à afficher sur ce compte dans les pages lues.</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
		<ListeLettres
			lettrages={c.lettrages}
			lignes={c.lignes}
			{regional}
			peutRompre={peutLettrer}
			compte={c.compte.numero}
			{surRompre}
		/>
	{/each}

	{#if suivant !== null}
		<p>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={enCours}
				onclick={chargerSuite}
			>
				Charger la suite des lignes
			</button>
		</p>
		<p class="aide">Les lignes sont lues par pages, dans l'ordre de la chaîne.</p>
	{/if}
</section>
