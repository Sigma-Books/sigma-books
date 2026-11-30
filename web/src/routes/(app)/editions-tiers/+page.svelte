<script lang="ts">
	import {
		figerFiltre,
		filtreTiersVide,
		lireEditionTiers,
		type EditionTiers,
		type FiltreTiers,
		type NatureEditionTiers
	} from '#lib/api/editions-tiers.ts';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { messageEditionTiers } from '#lib/api/messages-editions.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import FormulaireEditionTiers from '#lib/composants/editions-tiers/FormulaireEditionTiers.svelte';
	import NoticesEditionTiers from '#lib/composants/editions-tiers/NoticesEditionTiers.svelte';
	import TableBalanceAgee from '#lib/composants/editions-tiers/TableBalanceAgee.svelte';
	import TableBalanceTiers from '#lib/composants/editions-tiers/TableBalanceTiers.svelte';
	import TableBlocsTiers from '#lib/composants/editions-tiers/TableBlocsTiers.svelte';
	import IdentiteDossier from '#lib/composants/IdentiteDossier.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import {
		csvEditionTiers,
		nomFichierEditionTiers,
		type ContexteCsvTiers
	} from '#lib/csv-tiers.ts';
	import {
		OPTIONS_CSV_SANS_DOSSIER,
		optionsCsvParDefaut,
		SEPARATEURS_CSV,
		SEPARATEURS_DECIMAUX,
		type OptionsCsv
	} from '#lib/csv.ts';
	import { afficherDate } from '#lib/dates.ts';
	import {
		annuaireDe,
		curseurSuivant,
		editionTiersVide,
		fusionnerPage,
		libelleEditionTiers,
		libelleTiers
	} from '#lib/editions-tiers.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import { enregistrerFichier } from '#lib/telechargement.ts';
	import '#lib/styles/editions.css';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	type Etat =
		| { phase: 'repos' }
		| { phase: 'chargement' }
		| { phase: 'erreur'; erreur: ErreurApi }
		| {
				phase: 'ok';
				/** Pages lues jusqu'ici, fusionnées. */
				affichee: EditionTiers;
				/** Filtre de la première lecture, valeurs par défaut du serveur écrites : toutes les pages le reprennent. */
				fige: FiltreTiers;
				suiteEnCours: boolean;
				erreurSuite: ErreurApi | null;
		  };

	let nature = $derived<NatureEditionTiers>(data.nature);
	let filtre = $state<FiltreTiers>(filtreTiersVide());
	let etat = $state<Etat>({ phase: 'repos' });
	let detail = $state(false);
	let erreurExport = $state<string | null>(null);
	let optionsCsv = $state<OptionsCsv>({ ...OPTIONS_CSV_SANS_DOSSIER });
	/** Numéro de la dernière demande : une réponse tardive d'une demande périmée est ignorée. */
	let demande = 0;

	// Un autre dossier dans l'URL (retour arrière) : l'édition affichée est celle de l'ancien
	// dossier. Elle est retirée, les réponses en vol sont périmées et le filtre est remis à zéro.
	const cleDossier = $derived(
		data.contenu?.ok
			? `${data.contenu.valeur.contexte.cabinet}/${data.contenu.valeur.contexte.dossier}`
			: ''
	);
	$effect.pre(() => {
		void cleDossier;
		demande += 1;
		etat = { phase: 'repos' };
		erreurExport = null;
		filtre = { ...filtreTiersVide(), tiersReleve: data.tiersDemande ?? '' };
	});
	$effect.pre(() => {
		if (data.contenu?.ok) optionsCsv = optionsCsvParDefaut(data.contenu.valeur.contexte.regional);
	});

	async function afficher(cabinet: Uuid, dossier: Uuid): Promise<void> {
		const numero = ++demande;
		const demandee = nature;
		etat = { phase: 'chargement' };
		erreurExport = null;
		try {
			const f = $state.snapshot(filtre);
			const affichee = await lireEditionTiers(api, cabinet, dossier, demandee, f);
			if (numero === demande) {
				etat = {
					phase: 'ok',
					affichee,
					fige: figerFiltre(f, affichee),
					suiteEnCours: false,
					erreurSuite: null
				};
			}
		} catch (erreur) {
			if (!(erreur instanceof ErreurApi)) throw erreur;
			if (numero === demande) etat = { phase: 'erreur', erreur };
		}
	}

	/** Lit la page suivante avec le filtre figé ; rend vrai si la lecture a abouti. */
	async function chargerSuite(cabinet: Uuid, dossier: Uuid): Promise<boolean> {
		if (etat.phase !== 'ok' || etat.suiteEnCours) return false;
		const apres = curseurSuivant(etat.affichee);
		if (apres === null) return false;
		const numero = demande;
		const { affichee: courante, fige } = etat;
		etat.suiteEnCours = true;
		etat.erreurSuite = null;
		try {
			const page = await lireEditionTiers(api, cabinet, dossier, courante.nature, fige, apres);
			if (numero !== demande || etat.phase !== 'ok') return false;
			etat.affichee = fusionnerPage(courante, page);
			etat.suiteEnCours = false;
			return true;
		} catch (erreur) {
			if (!(erreur instanceof ErreurApi)) throw erreur;
			if (numero === demande && etat.phase === 'ok') {
				etat.erreurSuite = erreur;
				etat.suiteEnCours = false;
			}
			return false;
		}
	}

	async function toutCharger(cabinet: Uuid, dossier: Uuid): Promise<void> {
		while (await chargerSuite(cabinet, dossier)) {
			// Une page à la fois, jusqu'à la fin ou à la première erreur.
		}
	}

	function exporter(a: EditionTiers, c: ContexteCsvTiers): void {
		erreurExport = null;
		try {
			enregistrerFichier(
				new Blob([csvEditionTiers(a, { ...c, options: $state.snapshot(optionsCsv) })], {
					type: 'text/csv;charset=utf-8'
				}),
				nomFichierEditionTiers(a.nature, a.edition.au, a.edition.mode)
			);
		} catch {
			erreurExport = traduire('edition.export_impossible');
		}
	}
</script>

<svelte:head>
	<title>Éditions de tiers — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>Éditions de tiers</h1>
	<MessageErreur
		erreur={data.contenu.erreur}
		contexte="Les éditions de tiers n’ont pas pu être chargées."
	/>
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	{@const annuaire = annuaireDe(valeur.tiers, valeur.comptes)}
	<h1>Éditions de tiers — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="editions-tiers"
		role={contexte.membre.role}
	/>

	{#if valeur.tiersTronque}
		<div class="message message-avertissement" role="status">
			<p>{traduire('edition_tiers.liste_tronquee')}</p>
		</div>
	{/if}

	<FormulaireEditionTiers
		bind:nature
		bind:filtre
		regional={contexte.regional}
		exercices={valeur.exercices}
		journaux={valeur.journaux}
		identifiantsTiers={valeur.tiers.map((t) => t.id)}
		{annuaire}
		enCours={etat.phase === 'chargement'}
		surAfficher={() => void afficher(contexte.cabinet, contexte.dossier)}
	/>

	<section
		aria-labelledby="titre-resultat-tiers"
		aria-live="polite"
		aria-busy={etat.phase === 'chargement'}
	>
		<h2 id="titre-resultat-tiers" class="sr-only">Résultat de l’édition</h2>
		{#if etat.phase === 'repos'}
			<p class="aide">
				Choisissez une édition de tiers et ses filtres, puis affichez-la. Le serveur calcule les
				tranches, les résiduels, les soldes et les totaux ; l’édition est lue par pages de tiers.
			</p>
		{:else if etat.phase === 'chargement'}
			<p role="status">Calcul de l’édition en cours…</p>
		{:else if etat.phase === 'erreur'}
			<div class="message message-erreur" role="alert">
				<p>{messageEditionTiers(etat.erreur)}</p>
			</div>
		{:else}
			{@const a = etat.affichee}
			{@const suivant = curseurSuivant(a)}
			{@const csvContexte = {
				nomDossier: contexte.nomDossier.nom,
				regional: contexte.regional,
				exercices: valeur.exercices,
				options: optionsCsv,
				annuaire
			}}
			<h3>
				{libelleEditionTiers(a.nature)}
				{#if a.nature === 'releve'}
					— <bdi>{libelleTiers(a.edition.id, annuaire)}</bdi>
				{/if}
				—
				{#if a.edition.exercice === null || (a.nature === 'releve' && a.edition.contenu === 'ouvertes')}
					au {afficherDate(a.edition.au, contexte.regional)}
				{:else}
					{traduire('edition.exercice_code', { code: a.edition.exercice })}, du
					{afficherDate(a.edition.du, contexte.regional)} au
					{afficherDate(a.edition.au, contexte.regional)}
				{/if}
				<span class="badge">{a.edition.mode === 'provisoire' ? 'PROVISOIRE' : 'Définitive'}</span>
			</h3>
			<IdentiteDossier nom={contexte.nomDossier.nom} devise={contexte.regional.devise} />
			<NoticesEditionTiers edition={a.edition} incomplete={suivant !== null} />
			{#if editionTiersVide(a)}
				<p>Aucune ligne de tiers pour ces filtres.</p>
			{:else}
				<div class="barre-actions no-print">
					{#if a.nature === 'balance-agee'}
						<label class="choix-bom">
							<input type="checkbox" bind:checked={detail} />
							Détail des lignes ouvertes de chaque tiers
						</label>
					{/if}
					<button
						class="bouton bouton-secondaire"
						type="button"
						disabled={suivant !== null}
						aria-describedby={suivant !== null ? 'aide-export-tiers' : undefined}
						onclick={() => exporter(a, csvContexte)}
					>
						Exporter en CSV
					</button>
					<button class="bouton bouton-secondaire" type="button" onclick={() => window.print()}>
						Imprimer
					</button>
				</div>
				{#if suivant !== null}
					<p class="aide no-print" id="aide-export-tiers">
						L’export en CSV porte sur l’édition entière : chargez d’abord toutes les pages.
					</p>
				{/if}
				<details class="options-csv no-print">
					<summary>{traduire('csv.options')}</summary>
					<div class="grille-filtre">
						<div class="champ">
							<label for="csv-sep-tiers">{traduire('csv.option_separateur')}</label>
							<select id="csv-sep-tiers" bind:value={optionsCsv.separateur}>
								{#each SEPARATEURS_CSV as sep (sep)}
									<option value={sep}>
										{traduire(
											sep === ';'
												? 'csv.sep.pointvirgule'
												: sep === ','
													? 'csv.sep.virgule'
													: 'csv.sep.tabulation'
										)}
									</option>
								{/each}
							</select>
						</div>
						<div class="champ">
							<label for="csv-dec-tiers">{traduire('csv.option_decimal')}</label>
							<select id="csv-dec-tiers" bind:value={optionsCsv.separateurDecimal}>
								{#each SEPARATEURS_DECIMAUX as dec (dec)}
									<option value={dec}>
										{traduire(dec === ',' ? 'csv.dec.virgule' : 'csv.dec.point')}
									</option>
								{/each}
							</select>
						</div>
					</div>
					<label class="choix-bom">
						<input type="checkbox" bind:checked={optionsCsv.bom} />
						{traduire('csv.option_bom')}
					</label>
				</details>
				{#if erreurExport !== null}
					<div class="message message-erreur" role="alert"><p>{erreurExport}</p></div>
				{/if}
				{#if a.nature === 'balance-agee'}
					<TableBalanceAgee balance={a.edition} {annuaire} regional={contexte.regional} {detail} />
				{:else if a.nature === 'balance'}
					<TableBalanceTiers balance={a.edition} {annuaire} regional={contexte.regional} />
				{:else}
					<TableBlocsTiers blocs={a.edition.blocs} {annuaire} regional={contexte.regional} />
				{/if}
				{#if suivant !== null}
					<div class="barre-actions no-print">
						<button
							class="bouton bouton-secondaire"
							type="button"
							disabled={etat.suiteEnCours}
							onclick={() => void chargerSuite(contexte.cabinet, contexte.dossier)}
						>
							{etat.suiteEnCours ? 'Chargement…' : 'Charger la suite'}
						</button>
						<button
							class="bouton bouton-secondaire"
							type="button"
							disabled={etat.suiteEnCours}
							onclick={() => void toutCharger(contexte.cabinet, contexte.dossier)}
						>
							Charger toutes les pages
						</button>
					</div>
				{/if}
				{#if etat.erreurSuite !== null}
					<div class="message message-erreur" role="alert">
						<p>{messageEditionTiers(etat.erreurSuite)}</p>
					</div>
				{/if}
			{/if}
		{/if}
	</section>
{/if}
