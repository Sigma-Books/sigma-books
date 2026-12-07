<!--
	Fiche d'un compte de trésorerie : solde et avertissements du serveur, modification (nom, plafond,
	comptes d'écart de caisse, archivage ; compte, journal et type sont figés), arrêté de caisse
	(comptage, écart, brouillon d'écart proposé) et liste des arrêtés.

	Choix d'ergonomie : l'arrêté d'une caisse est un procès-verbal (comptage, solde comptable, écart),
	l'écart étant proposé en brouillon sur un compte désigné par caisse, excédent et manquant, comme
	les comptes de gain et de perte de caisse par journal d'Odoo (`account/views/account_journal_views.xml:98-99`,
	`profit_account_id` et `loss_account_id`, types cash et bank) ; l'interface ne calcule pas l'écart, le
	serveur le rend. Le formulaire d'arrêté est un choix Sigma (aucune vue d'arrêté dans Tryton ni Odoo).
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import type { Compte } from '#lib/api/referentiel.ts';
	import {
		arreterCaisse,
		listerArretes,
		modifierCompteTresorerie,
		type ArreteCaisse,
		type ArreteCree,
		type CompteTresorerie,
		type CorpsModificationCompte,
		DETAIL_ARRETE_MAX
	} from '#lib/api/tresorerie.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate, dateDuJour } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import { diagnostiquerMontant, versSaisie } from '#lib/montants.ts';
	import type { Regional } from '#lib/regional.ts';
	import { libelleTypeTresorerie } from '#lib/tresorerie.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';
	import AvertissementsTresorerie from './AvertissementsTresorerie.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		compte: CompteTresorerie;
		/** Comptes du plan : choix des comptes d'écart. */
		plan: readonly Compte[];
		arretes: readonly ArreteCaisse[];
		regional: Regional;
		/** Masquage seulement : le serveur refuse hors des rôles admis. */
		peutParametrer: boolean;
		peutArreter: boolean;
		/** Appelé après un changement : la page relit la liste. */
		onmaj: () => void;
	}

	let {
		cabinet,
		dossier,
		compte,
		plan,
		arretes,
		regional,
		peutParametrer,
		peutArreter,
		onmaj
	}: Props = $props();

	// La fiche est recréée par `{#key}` pour chaque compte : l'état initial vient du compte rendu.
	// svelte-ignore state_referenced_locally
	let nom = $state(compte.nom);
	// svelte-ignore state_referenced_locally
	let plafond = $state(compte.plafond === null ? '' : versSaisie(compte.plafond, regional));
	// svelte-ignore state_referenced_locally
	let excedent = $state(compte.compte_excedent?.numero ?? '');
	// svelte-ignore state_referenced_locally
	let manquant = $state(compte.compte_manquant?.numero ?? '');
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let fait = $state(false);
	let zone = $state<HTMLElement>();

	const candidats = $derived(plan.filter((c) => c.actif && c.mouvement));
	const estCaisse = $derived(compte.type === 'caisse');

	async function modifier(corps: CorpsModificationCompte): Promise<void> {
		if (enCours) return;
		erreur = null;
		fait = false;
		enCours = true;
		try {
			await modifierCompteTresorerie(api, cabinet, dossier, compte.id, corps);
			fait = true;
			onmaj();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	function enregistrer(e: SubmitEvent): void {
		e.preventDefault();
		const corps: CorpsModificationCompte = {};
		if (nom.trim() !== compte.nom) corps.nom = nom.trim();
		if (estCaisse) {
			const lu = plafond.trim() === '' ? null : diagnostiquerMontant(plafond, regional);
			if (lu !== null && !lu.ok) {
				erreur = null;
				plafondIllisible = true;
				return;
			}
			plafondIllisible = false;
			const nouveau = lu === null ? null : lu.montant;
			if (nouveau !== compte.plafond) corps.plafond = nouveau;
			if ((excedent || null) !== (compte.compte_excedent?.numero ?? null)) {
				corps.compte_excedent = excedent || null;
			}
			if ((manquant || null) !== (compte.compte_manquant?.numero ?? null)) {
				corps.compte_manquant = manquant || null;
			}
		}
		void modifier(corps);
	}
	let plafondIllisible = $state(false);

	// --- Arrêté de caisse -------------------------------------------------------------------
	// svelte-ignore state_referenced_locally
	let date = $state(dateDuJour(regional.fuseau));
	let comptage = $state('');
	let detail = $state('');
	let tenteArrete = $state(false);
	let enCoursArrete = $state(false);
	let erreurArrete = $state<ErreurApi | null>(null);
	let resultat = $state<ArreteCree | null>(null);
	let rechargementImpossible = $state(false);
	let liste = $state<readonly ArreteCaisse[] | null>(null);
	let zoneArrete = $state<HTMLElement>();

	const lectureComptage = $derived(
		comptage.trim() === '' ? null : diagnostiquerMontant(comptage, regional)
	);
	const lignesDetail = $derived(
		detail
			.split('\n')
			.map((l) => l.trim())
			.filter((l) => l !== '')
	);
	const problemeArrete = $derived.by(() => {
		if (lectureComptage === null) return 'Indiquez le montant compté.';
		if (!lectureComptage.ok)
			return 'Le montant compté n’est pas lisible (nombre de décimales de la devise).';
		if (lignesDetail.length > DETAIL_ARRETE_MAX)
			return `Le détail a trop de lignes (${DETAIL_ARRETE_MAX} au plus).`;
		return null;
	});

	async function arreter(e: SubmitEvent): Promise<void> {
		e.preventDefault();
		tenteArrete = true;
		erreurArrete = null;
		resultat = null;
		if (enCoursArrete || problemeArrete !== null || lectureComptage === null || !lectureComptage.ok)
			return;
		enCoursArrete = true;
		try {
			resultat = await arreterCaisse(api, cabinet, dossier, compte.id, {
				date,
				montant_compte: lectureComptage.montant,
				detail: lignesDetail
			});
			comptage = '';
			detail = '';
			tenteArrete = false;
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreurArrete = err;
			enCoursArrete = false;
			await tick();
			zoneArrete?.focus();
			return;
		}
		// L'arrêté est enregistré : un échec de rechargement ne le contredit pas (message distinct).
		try {
			liste = await listerArretes(api, cabinet, dossier, compte.id);
			rechargementImpossible = false;
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			rechargementImpossible = true;
		}
		try {
			onmaj();
		} finally {
			enCoursArrete = false;
		}
		await tick();
		zoneArrete?.focus();
	}

	const arretesAffiches = $derived(liste ?? arretes);
</script>

<section aria-labelledby="titre-fiche-treso">
	<h2 id="titre-fiche-treso">
		<bdi>{compte.nom}</bdi> — {libelleTypeTresorerie(compte.type)}
	</h2>
	<p>
		Compte <span class="mono">{compte.compte.numero}</span>, journal
		<span class="mono">{compte.journal.code}</span>, devise {compte.devise}. Solde des écritures
		validées : <strong>{afficherMontant(compte.solde, regional)} {regional.devise}</strong>.
		{compte.archive ? 'Compte archivé.' : ''}
	</p>
	<AvertissementsTresorerie
		avertissements={compte.avertissements}
		{regional}
		numero={compte.compte.numero}
	/>

	{#if peutParametrer}
		<h3>Modifier</h3>
		<p class="aide">
			Le compte, le journal et le type sont figés. Le nom, le plafond et les comptes d’écart se
			changent ; chaque changement est journalisé.
		</p>
		<div bind:this={zone} tabindex="-1" aria-live="polite">
			{#if erreur}<MessageMetier
					{erreur}
					contexte="La modification n’a pas été enregistrée."
				/>{/if}
			{#if plafondIllisible}
				<div class="message message-erreur" role="alert">
					<p>Le plafond n’est pas un montant lisible.</p>
				</div>
			{/if}
			{#if fait}<div class="message message-succes" role="status">
					<p>Modification enregistrée.</p>
				</div>{/if}
		</div>
		<form onsubmit={enregistrer} novalidate>
			<div class="grille-filtre">
				<div class="champ">
					<label for="fiche-nom">Nom</label>
					<input id="fiche-nom" type="text" bind:value={nom} maxlength="100" autocomplete="off" />
				</div>
				{#if estCaisse}
					<div class="champ">
						<label for="fiche-plafond">Plafond ({regional.devise}, vide : aucun)</label>
						<input
							id="fiche-plafond"
							type="text"
							inputmode="decimal"
							bind:value={plafond}
							autocomplete="off"
						/>
					</div>
					<div class="champ">
						<label for="fiche-excedent">Compte d’écart en excédent</label>
						<select id="fiche-excedent" bind:value={excedent}>
							<option value="">— Aucun —</option>
							{#each candidats as c (c.id)}
								<option value={c.numero}>{c.numero} — {c.intitule}</option>
							{/each}
						</select>
					</div>
					<div class="champ">
						<label for="fiche-manquant">Compte d’écart en manquant</label>
						<select id="fiche-manquant" bind:value={manquant}>
							<option value="">— Aucun —</option>
							{#each candidats as c (c.id)}
								<option value={c.numero}>{c.numero} — {c.intitule}</option>
							{/each}
						</select>
					</div>
				{/if}
			</div>
			<div class="barre-actions">
				<button type="submit" class="bouton" disabled={enCours}>Enregistrer</button>
				<button
					type="button"
					class="bouton bouton-secondaire"
					disabled={enCours}
					onclick={() => modifier({ archive: !compte.archive })}
				>
					{compte.archive ? 'Désarchiver' : 'Archiver'}
				</button>
			</div>
			{#if !compte.archive}
				<p class="aide">
					Un compte archivé n’accepte plus de comptabilisation (arrêté de caisse, brouillon proposé)
					; déposer et analyser un relevé restent possibles.
				</p>
			{/if}
		</form>
	{/if}

	{#if estCaisse}
		<h3 id="titre-arrete">Arrêté de caisse</h3>
		{#if peutArreter}
			<p class="aide">
				Le comptage est conservé comme pièce interne ; l’écart avec le solde comptable est proposé
				en brouillon (jamais validé) sur le compte d’écart désigné de la caisse. Sans compte
				désigné, l’arrêté est enregistré avec un avertissement.
			</p>
			<div bind:this={zoneArrete} tabindex="-1" aria-live="polite">
				{#if erreurArrete}<MessageMetier
						erreur={erreurArrete}
						contexte="L’arrêté n’a pas été enregistré."
					/>{/if}
				{#if rechargementImpossible}
					<div class="message message-avertissement" role="status">
						<p>{traduire('tresorerie.arrete.rechargement')}</p>
					</div>
				{/if}
				{#if resultat}
					<div class="message message-succes" role="status">
						<p>
							Arrêté du {afficherDate(resultat.date, regional)} enregistré : compté
							{afficherMontant(resultat.montant_compte, regional)}
							{regional.devise}, solde comptable
							{afficherMontant(resultat.solde_comptable, regional)}
							{regional.devise}, écart
							{afficherMontant(resultat.ecart, regional)}
							{regional.devise}.
							{resultat.brouillon === null
								? 'Aucun brouillon d’écart.'
								: 'Un brouillon d’écart a été proposé dans le brouillard.'}
						</p>
					</div>
					<AvertissementsTresorerie
						avertissements={resultat.avertissements}
						{regional}
						numero={compte.compte.numero}
					/>
				{/if}
			</div>
			<form onsubmit={arreter} novalidate>
				<div class="grille-filtre">
					<div class="champ">
						<label for="arrete-date">Date de l’arrêté</label>
						<input id="arrete-date" type="date" bind:value={date} />
					</div>
					<div class="champ">
						<label for="arrete-montant">Montant compté ({regional.devise})</label>
						<input
							id="arrete-montant"
							type="text"
							inputmode="decimal"
							bind:value={comptage}
							autocomplete="off"
							aria-invalid={tenteArrete && problemeArrete !== null ? 'true' : undefined}
							aria-describedby="arrete-probleme"
						/>
					</div>
				</div>
				<div class="champ">
					<label for="arrete-detail">
						Détail du comptage (une ligne par coupure ou par sac, facultatif)
					</label>
					<textarea id="arrete-detail" rows="4" bind:value={detail} maxlength="20000"></textarea>
				</div>
				<p
					id="arrete-probleme"
					class="aide"
					role={tenteArrete && problemeArrete !== null ? 'alert' : undefined}
				>
					{tenteArrete && problemeArrete !== null ? problemeArrete : ''}
				</p>
				<button type="submit" class="bouton" disabled={enCoursArrete}>Enregistrer l’arrêté</button>
			</form>
		{/if}

		{#if arretesAffiches.length === 0}
			<p>Aucun arrêté de caisse enregistré.</p>
		{:else}
			<div class="defilement" role="region" aria-label="Arrêtés de caisse">
				<table class="table-edition">
					<caption>Arrêtés de caisse ({regional.devise})</caption>
					<thead>
						<tr>
							<th scope="col">Date</th>
							<th scope="col" class="num">Compté</th>
							<th scope="col" class="num">Solde comptable</th>
							<th scope="col" class="num">Écart</th>
							<th scope="col">Brouillon d’écart</th>
						</tr>
					</thead>
					<tbody>
						{#each arretesAffiches as a (a.id)}
							<tr>
								<td>{afficherDate(a.date, regional)}</td>
								<td class="num">{afficherMontant(a.montant_compte, regional)}</td>
								<td class="num">{afficherMontant(a.solde_comptable, regional)}</td>
								<td class="num">{afficherMontant(a.ecart, regional)}</td>
								<td>{a.brouillon === null ? 'Aucun' : 'Proposé'}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}
	{/if}
</section>
